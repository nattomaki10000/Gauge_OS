//! Notifications （車内放送）: the `org.freedesktop.Notifications`
//! D-Bus service plus the pure queue logic behind it.
//!
//! The UI lives in the shell process (see `crate::shell`): the shell
//! owns a [`NotificationStore`], starts the D-Bus service on a
//! background thread via [`start_service`], and polls the store from
//! its main loop (the same cadence as the state file). Cards are
//! drawn top-right, never take keyboard focus, and a click dismisses
//! them.
//!
//! D-Bus is provided by `zbus` (pure Rust, async-io based; the
//! blocking API is used so no async runtime leaks into the shell).
//! That keeps CI free of extra system libraries — no libdbus — at
//! the cost of a handful of pure-Rust crates in `Cargo.lock`.
//!
//! Failure policy: if the session bus is unreachable or another
//! notification daemon already owns the name, [`start_service`]
//! returns an error, the shell logs it, and everything else (bar,
//! launcher, overview) keeps working without notifications.
//!
//! Spec notes (Desktop Notifications Specification 1.2):
//! - `Notify` / `CloseNotification` / `GetCapabilities` /
//!   `GetServerInformation` and the `NotificationClosed` signal.
//! - `expire_timeout`: `-1` (or any negative) = server default
//!   ([`DEFAULT_TIMEOUT`]), `0` = never expires, positive =
//!   milliseconds. The countdown starts when a card becomes
//!   visible, not while it waits in the queue.
//! - `replaces_id`: replaces the existing notification in place
//!   (same ID, same stack position, fresh timeout). An unknown
//!   `replaces_id` is treated as a brand-new notification.
//! - Markup in the body is stripped, not rendered, so only the
//!   `body` capability is advertised (not `body-markup`).
//! - Actions and icons are accepted and ignored, so `actions` is
//!   not advertised either.

use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use zbus::{
    blocking::connection::Builder as ConnectionBuilder,
    fdo::{RequestNameFlags, RequestNameReply},
    interface,
    object_server::SignalEmitter,
    zvariant::OwnedValue,
};

/// Well-known bus name and object path of the service.
pub const BUS_NAME: &str = "org.freedesktop.Notifications";
pub const OBJECT_PATH: &str = "/org/freedesktop/Notifications";

/// Cards shown at once; further notifications wait in the queue.
pub const MAX_VISIBLE: usize = 4;
/// Queue cap. Beyond this the oldest queued notification is dropped
/// (closed with reason 4, "undefined") so a chatty app cannot grow
/// memory without bound in a 4GB guest.
pub const MAX_QUEUED: usize = 32;
/// Timeout used when `expire_timeout` is negative.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(5);
/// Upper bound for an explicit `expire_timeout`, so a bogus huge
/// value cannot pin a card (or overflow `Instant`) forever.
pub const MAX_TIMEOUT: Duration = Duration::from_secs(3600);
/// Text caps (characters): cards show at most a few lines anyway,
/// and wrapping is per-character, so a megabyte body from a buggy
/// app must not stall the shell.
pub const MAX_SUMMARY_CHARS: usize = 500;
pub const MAX_BODY_CHARS: usize = 2000;

/// `NotificationClosed` reason codes from the spec.
pub mod close_reason {
    /// The notification expired.
    pub const EXPIRED: u32 = 1;
    /// The user dismissed it (click on the card).
    pub const DISMISSED: u32 = 2;
    /// Closed by a `CloseNotification` call.
    pub const CLOSED_BY_CALL: u32 = 3;
    /// Undefined / other (queue overflow drop).
    pub const UNDEFINED: u32 = 4;
}

/// Urgency hint (`urgency` byte in the hints dict: 0/1/2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Urgency {
    Low,
    #[default]
    Normal,
    Critical,
}

impl Urgency {
    pub fn from_hint(value: u8) -> Self {
        match value {
            0 => Self::Low,
            2 => Self::Critical,
            // 1 and anything out of range: normal.
            _ => Self::Normal,
        }
    }
}

/// One notification, as displayed (markup already stripped).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notification {
    pub id: u32,
    pub app_name: String,
    pub summary: String,
    pub body: String,
    pub urgency: Urgency,
    /// How long the card stays once visible; `None` = persistent.
    pub timeout: Option<Duration>,
    /// When the visible card expires; `None` while queued or
    /// persistent.
    pub deadline: Option<Instant>,
}

impl Notification {
    /// Fraction of the timeout remaining (1.0 = just shown), for
    /// the card's progress bar. `None` when persistent/queued.
    pub fn remaining_fraction(&self, now: Instant) -> Option<f32> {
        let (timeout, deadline) = (self.timeout?, self.deadline?);
        if timeout.is_zero() {
            return Some(0.0);
        }
        let remaining = deadline.saturating_duration_since(now);
        Some((remaining.as_secs_f32() / timeout.as_secs_f32()).clamp(0.0, 1.0))
    }
}

/// Input for [`NotificationStore::notify`], already extracted from
/// the D-Bus call.
#[derive(Debug, Clone, Default)]
pub struct NotifyRequest {
    pub app_name: String,
    pub replaces_id: u32,
    pub summary: String,
    pub body: String,
    pub urgency: Urgency,
    /// Raw `expire_timeout` from the wire (milliseconds).
    pub expire_timeout_ms: i32,
}

/// Map the wire `expire_timeout` to a display timeout.
pub fn timeout_from_expire_ms(expire_timeout_ms: i32) -> Option<Duration> {
    match expire_timeout_ms {
        ms if ms < 0 => Some(DEFAULT_TIMEOUT),
        0 => None,
        ms => Some(Duration::from_millis(ms as u64).min(MAX_TIMEOUT)),
    }
}

/// A notification that left the store; the shell turns these into
/// `NotificationClosed` signals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClosedNotification {
    pub id: u32,
    pub reason: u32,
}

/// Visible cards plus the waiting queue. Shared between the D-Bus
/// thread (writes) and the shell main loop (expiry, clicks, draw)
/// behind a mutex; every mutation bumps `version` so the shell can
/// tell cheaply whether anything changed.
#[derive(Debug)]
pub struct NotificationStore {
    visible: Vec<Notification>,
    queued: VecDeque<Notification>,
    next_id: u32,
    version: u64,
    pending_closed: Vec<ClosedNotification>,
}

impl Default for NotificationStore {
    fn default() -> Self {
        Self::new()
    }
}

impl NotificationStore {
    pub fn new() -> Self {
        Self {
            visible: Vec::new(),
            queued: VecDeque::new(),
            next_id: 1,
            version: 0,
            pending_closed: Vec::new(),
        }
    }

    /// Monotonic change counter (starts at 0, bumps on any
    /// visible/queued change).
    pub fn version(&self) -> u64 {
        self.version
    }

    /// Cards currently on screen, oldest first (top of the stack).
    pub fn visible(&self) -> &[Notification] {
        &self.visible
    }

    pub fn queued_len(&self) -> usize {
        self.queued.len()
    }

    /// Drain closed notifications awaiting a `NotificationClosed`
    /// signal.
    pub fn take_pending_closed(&mut self) -> Vec<ClosedNotification> {
        std::mem::take(&mut self.pending_closed)
    }

    fn alloc_id(&mut self) -> u32 {
        // IDs must never be 0 and must not collide with a live one
        // (matters after the u32 counter wraps, practically never).
        loop {
            let id = self.next_id;
            self.next_id = self.next_id.wrapping_add(1).max(1);
            if id != 0 && !self.contains(id) {
                return id;
            }
        }
    }

    fn contains(&self, id: u32) -> bool {
        self.visible.iter().any(|n| n.id == id) || self.queued.iter().any(|n| n.id == id)
    }

    /// Add or replace a notification. Returns its ID.
    pub fn notify(&mut self, request: NotifyRequest, now: Instant) -> u32 {
        let timeout = timeout_from_expire_ms(request.expire_timeout_ms);
        let make = |id: u32, deadline: Option<Instant>| Notification {
            id,
            app_name: truncate_chars(request.app_name.trim(), MAX_SUMMARY_CHARS),
            summary: truncate_chars(&strip_markup(&request.summary), MAX_SUMMARY_CHARS),
            body: truncate_chars(&strip_markup(&request.body), MAX_BODY_CHARS),
            urgency: request.urgency,
            timeout,
            deadline,
        };

        // Replacement: same ID, same position, fresh countdown.
        if request.replaces_id != 0 {
            if let Some(slot) = self
                .visible
                .iter_mut()
                .find(|n| n.id == request.replaces_id)
            {
                let id = slot.id;
                *slot = make(id, timeout.map(|t| now + t));
                self.version += 1;
                return id;
            }
            if let Some(slot) = self.queued.iter_mut().find(|n| n.id == request.replaces_id) {
                let id = slot.id;
                *slot = make(id, None);
                self.version += 1;
                return id;
            }
            // Unknown replaces_id: fall through as a new notification.
        }

        let id = self.alloc_id();
        if self.visible.len() < MAX_VISIBLE {
            self.visible.push(make(id, timeout.map(|t| now + t)));
        } else {
            if self.queued.len() >= MAX_QUEUED
                && let Some(dropped) = self.queued.pop_front()
            {
                self.pending_closed.push(ClosedNotification {
                    id: dropped.id,
                    reason: close_reason::UNDEFINED,
                });
            }
            self.queued.push_back(make(id, None));
        }
        self.version += 1;
        id
    }

    /// Remove a notification (click, `CloseNotification`, …) and
    /// promote the head of the queue. Returns whether it existed.
    /// A `NotificationClosed` entry is queued for the shell to emit.
    pub fn close(&mut self, id: u32, reason: u32, now: Instant) -> bool {
        let removed = if let Some(pos) = self.visible.iter().position(|n| n.id == id) {
            self.visible.remove(pos);
            true
        } else if let Some(pos) = self.queued.iter().position(|n| n.id == id) {
            self.queued.remove(pos);
            true
        } else {
            false
        };
        if removed {
            self.pending_closed.push(ClosedNotification { id, reason });
            self.promote(now);
            self.version += 1;
        }
        removed
    }

    /// Expire every visible card whose deadline has passed,
    /// promoting queued ones (their countdown starts now).
    /// Returns how many expired.
    pub fn expire(&mut self, now: Instant) -> usize {
        let mut expired = 0;
        let mut index = 0;
        while index < self.visible.len() {
            if self.visible[index]
                .deadline
                .is_some_and(|deadline| deadline <= now)
            {
                let gone = self.visible.remove(index);
                self.pending_closed.push(ClosedNotification {
                    id: gone.id,
                    reason: close_reason::EXPIRED,
                });
                expired += 1;
            } else {
                index += 1;
            }
        }
        if expired > 0 {
            self.promote(now);
            self.version += 1;
        }
        expired
    }

    fn promote(&mut self, now: Instant) {
        while self.visible.len() < MAX_VISIBLE {
            let Some(mut next) = self.queued.pop_front() else {
                break;
            };
            next.deadline = next.timeout.map(|t| now + t);
            self.visible.push(next);
        }
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    match text.char_indices().nth(max_chars) {
        Some((index, _)) => text[..index].to_string(),
        None => text.to_string(),
    }
}

/// Strip HTML-ish markup from notification text: tags are removed
/// (`<br>` becomes a newline), the common entities are decoded, and
/// the result is trimmed. We advertise no `body-markup`, but plenty
/// of apps send markup anyway; showing raw `<b>` would be worse.
pub fn strip_markup(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '<' => {
                // Collect the tag; an unterminated '<' is literal.
                let mut tag = String::new();
                let mut closed = false;
                for next in chars.by_ref() {
                    if next == '>' {
                        closed = true;
                        break;
                    }
                    tag.push(next);
                    if tag.len() > 64 {
                        break;
                    }
                }
                if !closed {
                    out.push('<');
                    out.push_str(&tag);
                } else if tag
                    .trim()
                    .trim_end_matches('/')
                    .trim()
                    .eq_ignore_ascii_case("br")
                {
                    out.push('\n');
                }
                // Any other tag: dropped, inner text kept.
            }
            '&' => {
                let mut entity = String::new();
                let mut closed = false;
                for next in chars.by_ref() {
                    if next == ';' {
                        closed = true;
                        break;
                    }
                    if next.is_whitespace() || entity.len() > 10 {
                        entity.push(next);
                        break;
                    }
                    entity.push(next);
                }
                match (closed, decode_entity(&entity)) {
                    (true, Some(decoded)) => out.push(decoded),
                    _ => {
                        out.push('&');
                        out.push_str(&entity);
                        if closed {
                            out.push(';');
                        }
                    }
                }
            }
            _ => out.push(ch),
        }
    }
    out.trim().to_string()
}

fn decode_entity(entity: &str) -> Option<char> {
    match entity {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => {
            let code = if let Some(hex) = entity.strip_prefix("#x").or(entity.strip_prefix("#X")) {
                u32::from_str_radix(hex, 16).ok()?
            } else {
                entity.strip_prefix('#')?.parse().ok()?
            };
            char::from_u32(code)
        }
    }
}

// ---------------------------------------------------------------------
// D-Bus service
// ---------------------------------------------------------------------

/// The D-Bus interface object. Method calls arrive on zbus's own
/// threads and only touch the shared store; `NotificationClosed`
/// signals are emitted by the shell main loop (see
/// [`NotificationService::emit_closed`]) so expiry and clicks —
/// which happen there — share one path.
struct NotificationsInterface {
    store: Arc<Mutex<NotificationStore>>,
}

#[interface(name = "org.freedesktop.Notifications")]
impl NotificationsInterface {
    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        app_name: &str,
        replaces_id: u32,
        _app_icon: &str,
        summary: &str,
        body: &str,
        _actions: Vec<String>,
        hints: HashMap<String, OwnedValue>,
        expire_timeout: i32,
    ) -> u32 {
        let urgency = hints
            .get("urgency")
            .and_then(|value| value.downcast_ref::<u8>().ok())
            .map(Urgency::from_hint)
            .unwrap_or_default();
        let request = NotifyRequest {
            app_name: app_name.to_string(),
            replaces_id,
            summary: summary.to_string(),
            body: body.to_string(),
            urgency,
            expire_timeout_ms: expire_timeout,
        };
        let mut store = self.store.lock().unwrap();
        let id = store.notify(request, Instant::now());
        eprintln!(
            "gauge-shell: 車内放送 #{id} from {app_name:?}: {summary:?} \
             (visible {}, queued {})",
            store.visible().len(),
            store.queued_len()
        );
        id
    }

    fn close_notification(&self, id: u32) {
        let mut store = self.store.lock().unwrap();
        // Unknown IDs are silently ignored, per common daemon
        // behaviour; the signal is queued by the store either way
        // only when something was actually closed.
        store.close(id, close_reason::CLOSED_BY_CALL, Instant::now());
    }

    fn get_capabilities(&self) -> Vec<&'static str> {
        // Body text yes; markup is stripped rather than rendered,
        // actions/icons are ignored — do not advertise them.
        vec!["body"]
    }

    fn get_server_information(&self) -> (&'static str, &'static str, &'static str, &'static str) {
        (
            "Gauge 車内放送",
            "Gauge OS",
            env!("CARGO_PKG_VERSION"),
            "1.2",
        )
    }

    #[zbus(signal)]
    async fn notification_closed(
        emitter: &SignalEmitter<'_>,
        id: u32,
        reason: u32,
    ) -> zbus::Result<()>;
}

/// Handle to the running service, held by the shell so it can emit
/// `NotificationClosed` signals. Dropping it releases the bus name.
pub struct NotificationService {
    connection: zbus::blocking::Connection,
}

impl NotificationService {
    /// Emit `NotificationClosed` for each closed notification.
    /// Failures (bus went away) are logged, never fatal.
    pub fn emit_closed(&self, closed: &[ClosedNotification]) {
        if closed.is_empty() {
            return;
        }
        let iface_ref = match self
            .connection
            .object_server()
            .interface::<_, NotificationsInterface>(OBJECT_PATH)
        {
            Ok(iface_ref) => iface_ref,
            Err(err) => {
                eprintln!("gauge-shell: cannot emit NotificationClosed: {err}");
                return;
            }
        };
        for entry in closed {
            if let Err(err) = zbus::block_on(NotificationsInterface::notification_closed(
                iface_ref.signal_emitter(),
                entry.id,
                entry.reason,
            )) {
                eprintln!(
                    "gauge-shell: NotificationClosed #{} failed: {err}",
                    entry.id
                );
            }
        }
    }
}

/// Connect to the session bus, claim `org.freedesktop.Notifications`
/// and serve the interface. The connection's internal threads
/// dispatch method calls; the caller just keeps the returned handle
/// alive.
///
/// Errors (no session bus, name already owned by another daemon,
/// …) are returned for the shell to log — notifications are then
/// simply unavailable and the shell runs on.
pub fn start_service(
    store: Arc<Mutex<NotificationStore>>,
) -> Result<NotificationService, zbus::Error> {
    // Serve the interface first, then claim the name explicitly:
    // the builder's `name()` discards the RequestName reply (and
    // defaults to AllowReplacement | ReplaceExisting), so it would
    // silently queue behind — or steal from — another daemon.
    // With only DoNotQueue, an existing owner means we back off
    // and report NameTaken for the shell to log.
    let connection = ConnectionBuilder::session()?
        .serve_at(OBJECT_PATH, NotificationsInterface { store })?
        .build()?;
    match connection.request_name_with_flags(BUS_NAME, RequestNameFlags::DoNotQueue.into())? {
        RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner => {
            Ok(NotificationService { connection })
        }
        RequestNameReply::Exists | RequestNameReply::InQueue => Err(zbus::Error::NameTaken),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(summary: &str) -> NotifyRequest {
        NotifyRequest {
            app_name: "test".to_string(),
            summary: summary.to_string(),
            expire_timeout_ms: -1,
            ..Default::default()
        }
    }

    #[test]
    fn expire_timeout_mapping() {
        assert_eq!(timeout_from_expire_ms(-1), Some(DEFAULT_TIMEOUT));
        assert_eq!(timeout_from_expire_ms(-100), Some(DEFAULT_TIMEOUT));
        assert_eq!(timeout_from_expire_ms(0), None);
        assert_eq!(
            timeout_from_expire_ms(2500),
            Some(Duration::from_millis(2500))
        );
        assert_eq!(timeout_from_expire_ms(i32::MAX), Some(MAX_TIMEOUT));
    }

    #[test]
    fn notify_assigns_ids_and_expires() {
        let start = Instant::now();
        let mut store = NotificationStore::new();
        let first = store.notify(request("one"), start);
        let second = store.notify(
            NotifyRequest {
                expire_timeout_ms: 0, // persistent
                ..request("two")
            },
            start,
        );
        assert_ne!(first, 0);
        assert_ne!(first, second);
        assert_eq!(store.visible().len(), 2);

        // Before the default timeout: nothing expires.
        assert_eq!(store.expire(start + Duration::from_secs(4)), 0);
        // After it: only the timed one goes, reason = expired.
        assert_eq!(store.expire(start + DEFAULT_TIMEOUT), 1);
        assert_eq!(store.visible().len(), 1);
        assert_eq!(store.visible()[0].id, second);
        assert_eq!(
            store.take_pending_closed(),
            vec![ClosedNotification {
                id: first,
                reason: close_reason::EXPIRED
            }]
        );
        // Persistent never expires.
        assert_eq!(store.expire(start + Duration::from_secs(86_400)), 0);
    }

    #[test]
    fn queue_promotes_and_starts_countdown_on_show() {
        let start = Instant::now();
        let mut store = NotificationStore::new();
        let mut ids = Vec::new();
        for index in 0..MAX_VISIBLE + 2 {
            ids.push(store.notify(request(&format!("n{index}")), start));
        }
        assert_eq!(store.visible().len(), MAX_VISIBLE);
        assert_eq!(store.queued_len(), 2);
        assert!(store.visible()[0].deadline.is_some());

        // Dismiss the first card: the queue head is promoted and
        // its countdown starts at promotion time, not arrival.
        let later = start + Duration::from_secs(3);
        assert!(store.close(ids[0], close_reason::DISMISSED, later));
        assert_eq!(store.visible().len(), MAX_VISIBLE);
        assert_eq!(store.queued_len(), 1);
        let promoted = store.visible().last().unwrap();
        assert_eq!(promoted.id, ids[MAX_VISIBLE]);
        assert_eq!(promoted.deadline, Some(later + DEFAULT_TIMEOUT));
        assert_eq!(
            store.take_pending_closed(),
            vec![ClosedNotification {
                id: ids[0],
                reason: close_reason::DISMISSED
            }]
        );

        // Closing an unknown ID is a no-op.
        assert!(!store.close(999_999, close_reason::CLOSED_BY_CALL, later));
        assert!(store.take_pending_closed().is_empty());
    }

    #[test]
    fn queue_overflow_drops_oldest() {
        let start = Instant::now();
        let mut store = NotificationStore::new();
        let total = MAX_VISIBLE + MAX_QUEUED + 1;
        let mut ids = Vec::new();
        for index in 0..total {
            ids.push(store.notify(request(&format!("n{index}")), start));
        }
        assert_eq!(store.visible().len(), MAX_VISIBLE);
        assert_eq!(store.queued_len(), MAX_QUEUED);
        // The first queued one was dropped with reason "undefined".
        assert_eq!(
            store.take_pending_closed(),
            vec![ClosedNotification {
                id: ids[MAX_VISIBLE],
                reason: close_reason::UNDEFINED
            }]
        );
    }

    #[test]
    fn replaces_id_replaces_in_place() {
        let start = Instant::now();
        let mut store = NotificationStore::new();
        let first = store.notify(request("進捗 10%"), start);
        let second = store.notify(request("other"), start);

        // Replace the first card after 4s: same ID and position,
        // new text, countdown restarted from the replacement.
        let replaced = store.notify(
            NotifyRequest {
                replaces_id: first,
                ..request("進捗 90%")
            },
            start + Duration::from_secs(4),
        );
        assert_eq!(replaced, first);
        assert_eq!(store.visible().len(), 2);
        assert_eq!(store.visible()[0].summary, "進捗 90%");
        assert_eq!(store.visible()[1].id, second);
        // At start+5s the untouched card expires, the replaced
        // one (deadline start+9s) does not.
        assert_eq!(store.expire(start + DEFAULT_TIMEOUT), 1);
        assert_eq!(store.visible()[0].id, first);

        // Unknown replaces_id becomes a new notification.
        let fresh = store.notify(
            NotifyRequest {
                replaces_id: 424_242,
                ..request("fresh")
            },
            start,
        );
        assert_ne!(fresh, 424_242);
        assert!(store.visible().iter().any(|n| n.id == fresh));
    }

    #[test]
    fn replaces_queued_notification() {
        let start = Instant::now();
        let mut store = NotificationStore::new();
        for index in 0..MAX_VISIBLE {
            store.notify(request(&format!("v{index}")), start);
        }
        let queued = store.notify(request("queued old"), start);
        let replaced = store.notify(
            NotifyRequest {
                replaces_id: queued,
                ..request("queued new")
            },
            start,
        );
        assert_eq!(replaced, queued);
        assert_eq!(store.queued_len(), 1);
        // Promote it and check the new text arrived.
        let first_visible = store.visible()[0].id;
        assert!(store.close(first_visible, close_reason::DISMISSED, start));
        assert_eq!(store.visible().last().unwrap().summary, "queued new");
    }

    #[test]
    fn markup_is_stripped_and_entities_decoded() {
        assert_eq!(strip_markup("<b>太字</b>と<i>斜体</i>"), "太字と斜体");
        assert_eq!(
            strip_markup("一行目<br>二行目<br/>三行目"),
            "一行目\n二行目\n三行目"
        );
        assert_eq!(
            strip_markup("a &amp; b &lt;tag&gt; &quot;q&quot; &#39;s&#x27;"),
            "a & b <tag> \"q\" 's'"
        );
        assert_eq!(
            strip_markup("<a href=\"https://example.com\">リンク</a>"),
            "リンク"
        );
        // Unterminated / unknown markup stays literal.
        assert_eq!(strip_markup("1 < 2"), "1 < 2");
        assert_eq!(strip_markup("fish &chips;"), "fish &chips;");
        assert_eq!(strip_markup("  前後空白  "), "前後空白");
        assert_eq!(strip_markup(""), "");
    }

    #[test]
    fn oversized_text_is_capped() {
        let start = Instant::now();
        let mut store = NotificationStore::new();
        store.notify(
            NotifyRequest {
                summary: "あ".repeat(MAX_SUMMARY_CHARS + 100),
                body: "い".repeat(MAX_BODY_CHARS + 100),
                ..request("x")
            },
            start,
        );
        let notification = &store.visible()[0];
        assert_eq!(notification.summary.chars().count(), MAX_SUMMARY_CHARS);
        assert_eq!(notification.body.chars().count(), MAX_BODY_CHARS);
    }

    #[test]
    fn urgency_hint_mapping() {
        assert_eq!(Urgency::from_hint(0), Urgency::Low);
        assert_eq!(Urgency::from_hint(1), Urgency::Normal);
        assert_eq!(Urgency::from_hint(2), Urgency::Critical);
        assert_eq!(Urgency::from_hint(99), Urgency::Normal);
    }

    #[test]
    fn remaining_fraction_tracks_deadline() {
        let start = Instant::now();
        let mut store = NotificationStore::new();
        store.notify(request("timed"), start);
        store.notify(
            NotifyRequest {
                expire_timeout_ms: 0,
                ..request("persistent")
            },
            start,
        );
        let timed = &store.visible()[0];
        assert_eq!(timed.remaining_fraction(start), Some(1.0));
        let half = timed
            .remaining_fraction(start + DEFAULT_TIMEOUT / 2)
            .unwrap();
        assert!((half - 0.5).abs() < 0.01);
        assert_eq!(
            timed.remaining_fraction(start + DEFAULT_TIMEOUT * 2),
            Some(0.0)
        );
        assert_eq!(store.visible()[1].remaining_fraction(start), None);
    }

    #[test]
    fn version_bumps_on_change_only() {
        let start = Instant::now();
        let mut store = NotificationStore::new();
        assert_eq!(store.version(), 0);
        let id = store.notify(request("one"), start);
        assert_eq!(store.version(), 1);
        assert_eq!(store.expire(start), 0);
        assert_eq!(store.version(), 1);
        assert!(store.close(id, close_reason::DISMISSED, start));
        assert_eq!(store.version(), 2);
    }

    /// End-to-end against a real session bus. Ignored by default
    /// (CI has no session bus); run manually with e.g.
    /// `dbus-run-session -- cargo test notifications -- --ignored`.
    #[test]
    #[ignore = "needs a session bus (dbus-run-session)"]
    fn dbus_service_round_trip() {
        let store = Arc::new(Mutex::new(NotificationStore::new()));
        let service = start_service(store.clone()).expect("claim bus name");

        let connection = zbus::blocking::Connection::session().unwrap();
        let proxy =
            zbus::blocking::Proxy::new(&connection, BUS_NAME, OBJECT_PATH, BUS_NAME).unwrap();

        let capabilities: Vec<String> = proxy.call("GetCapabilities", &()).unwrap();
        assert_eq!(capabilities, vec!["body".to_string()]);
        let (name, vendor, _version, spec): (String, String, String, String) =
            proxy.call("GetServerInformation", &()).unwrap();
        assert_eq!(name, "Gauge 車内放送");
        assert_eq!(vendor, "Gauge OS");
        assert_eq!(spec, "1.2");

        let mut hints: HashMap<String, OwnedValue> = HashMap::new();
        hints.insert(
            "urgency".to_string(),
            OwnedValue::try_from(zbus::zvariant::Value::new(2u8)).unwrap(),
        );
        let id: u32 = proxy
            .call(
                "Notify",
                &(
                    "notify-send",
                    0u32,
                    "",
                    "テスト <b>件名</b>",
                    "本文 &amp; 続き",
                    Vec::<String>::new(),
                    hints,
                    0i32,
                ),
            )
            .unwrap();
        assert_ne!(id, 0);
        {
            let store = store.lock().unwrap();
            assert_eq!(store.visible().len(), 1);
            assert_eq!(store.visible()[0].summary, "テスト 件名");
            assert_eq!(store.visible()[0].body, "本文 & 続き");
            assert_eq!(store.visible()[0].urgency, Urgency::Critical);
            assert_eq!(store.visible()[0].timeout, None);
        }

        // A second service must fail to claim the name (another
        // daemon is already there) instead of stealing it.
        let other = Arc::new(Mutex::new(NotificationStore::new()));
        assert!(start_service(other).is_err());

        proxy.call::<_, _, ()>("CloseNotification", &(id,)).unwrap();
        let closed = store.lock().unwrap().take_pending_closed();
        assert_eq!(
            closed,
            vec![ClosedNotification {
                id,
                reason: close_reason::CLOSED_BY_CALL
            }]
        );
        // The NotificationClosed signal reaches a subscribed
        // client with the right id/reason.
        let (tx, rx) = std::sync::mpsc::channel();
        let listener_proxy =
            zbus::blocking::Proxy::new(&connection, BUS_NAME, OBJECT_PATH, BUS_NAME).unwrap();
        let mut signals = listener_proxy.receive_signal("NotificationClosed").unwrap();
        let listener = std::thread::spawn(move || {
            if let Some(message) = signals.next() {
                let _ = tx.send(message.body().deserialize::<(u32, u32)>());
            }
        });
        service.emit_closed(&closed);
        let received = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("NotificationClosed signal")
            .unwrap();
        assert_eq!(received, (id, close_reason::CLOSED_BY_CALL));
        listener.join().unwrap();
    }
}
