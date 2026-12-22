#!/bin/sh
# Gauge OS: portal(dmabuf修正)と設定点検のVM確認を1回でまとめる。
# ゲストのfootで: sh ~/guest-portal-check.sh
# 最後に出るブロックをそのまま貼り返してください。
BIN="${GAUGE_BIN:-$HOME/gauge-comp}"
echo "===== GAUGE PORTAL CHECK ====="
echo "-- binary --"
ls -l "$BIN" 2>&1
echo "-- env (foot) --"
echo "XDG_CURRENT_DESKTOP=$XDG_CURRENT_DESKTOP WAYLAND_DISPLAY=$WAYLAND_DISPLAY DISPLAY=$DISPLAY"
echo "-- check-config --"
"$BIN" --check-config 2>&1 | head -60
echo "-- ScreenCast AvailableSourceTypes (期待: u 1) --"
busctl --user get-property org.freedesktop.portal.Desktop \
  /org/freedesktop/portal/desktop \
  org.freedesktop.portal.ScreenCast AvailableSourceTypes 2>&1
echo "-- wayland interfaces --"
if command -v wayland-info >/dev/null 2>&1; then
  wayland-info 2>&1 | grep -E "zwlr_screencopy_manager_v1|zwp_linux_dmabuf_v1" || echo "(neither found)"
else
  echo "wayland-info not installed"
fi
echo "-- systemd user env --"
systemctl --user show-environment 2>&1 | grep -E "WAYLAND|XDG_CURRENT" || echo "(none)"
echo "-- portal services --"
systemctl --user is-active xdg-desktop-portal xdg-desktop-portal-wlr pipewire wireplumber 2>&1
echo "===== END ====="
