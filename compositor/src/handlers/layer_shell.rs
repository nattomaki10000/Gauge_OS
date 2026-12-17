//! wlr-layer-shell handler: bars, launchers, wallpapers, etc.
//!
//! Surfaces are mapped into the output's Smithay `LayerMap`, which
//! handles anchor/margin/exclusive-zone arrangement and layer order
//! (background < bottom < top < overlay) during rendering. The
//! compositor only has to:
//!
//! - map/unmap surfaces as they come and go,
//! - send the initial configure on first commit (see
//!   [`handle_layer_commit`]),
//! - keep the workspaces' usable area in sync with the exclusive
//!   zones (`Compositor::sync_usable_area`),
//! - route keyboard focus (exclusive / on-demand; see `crate::input`
//!   and `Compositor::refresh`).

use smithay::{
    desktop::{LayerSurface, PopupKind, WindowSurfaceType, layer_map_for_output},
    output::Output,
    reexports::wayland_server::protocol::{wl_output, wl_surface::WlSurface},
    wayland::{
        compositor::with_states,
        shell::{
            wlr_layer::{
                Layer, LayerSurface as WlrLayerSurface, LayerSurfaceData, WlrLayerShellHandler,
                WlrLayerShellState,
            },
            xdg::PopupSurface,
        },
    },
};

use crate::Compositor;

impl WlrLayerShellHandler for Compositor {
    fn shell_state(&mut self) -> &mut WlrLayerShellState {
        &mut self.layer_shell_state
    }

    fn new_layer_surface(
        &mut self,
        surface: WlrLayerSurface,
        wl_output: Option<wl_output::WlOutput>,
        _layer: Layer,
        namespace: String,
    ) {
        let layer = LayerSurface::new(surface, namespace.clone());
        let output = wl_output
            .as_ref()
            .and_then(Output::from_resource)
            .or_else(|| self.output.clone());
        match output {
            Some(output) => {
                let mut map = layer_map_for_output(&output);
                if let Err(err) = map.map_layer(&layer) {
                    eprintln!("gauge-comp: failed to map layer surface {namespace:?}: {err:?}");
                }
                drop(map);
                self.sync_usable_area();
            }
            None => {
                // No output yet (backend still starting); mapped in
                // `Compositor::map_output`.
                self.pending_layers.push((layer, namespace));
            }
        }
    }

    fn new_popup(&mut self, _parent: WlrLayerSurface, popup: PopupSurface) {
        let _ = self.popups.track_popup(PopupKind::Xdg(popup));
    }

    fn layer_destroyed(&mut self, surface: WlrLayerSurface) {
        self.pending_layers
            .retain(|(layer, _)| layer.layer_surface() != &surface);
        if let Some(output) = self.output.clone() {
            let found = {
                let map = layer_map_for_output(&output);
                map.layers()
                    .find(|layer| layer.layer_surface() == &surface)
                    .cloned()
            };
            if let Some(layer) = found {
                layer_map_for_output(&output).unmap_layer(&layer);
            }
        }
        // Exclusive zone may have shrunk; give the space back.
        self.sync_usable_area();
        self.refresh_pointer_focus();
    }
}

/// Called on every surface commit. If the surface is a layer surface,
/// arrange the layer map and send the initial configure if needed,
/// then keep the usable area in sync (exclusive zone may have
/// changed). Returns true if the surface was a layer surface.
pub fn handle_layer_commit(state: &mut Compositor, surface: &WlSurface) -> bool {
    let Some(output) = state.output.clone() else {
        return false;
    };
    let is_layer = {
        let map = layer_map_for_output(&output);
        map.layer_for_surface(surface, WindowSurfaceType::TOPLEVEL)
            .is_some()
    };
    if !is_layer {
        return false;
    }

    let initial_configure_sent = with_states(surface, |states| {
        states
            .data_map
            .get::<LayerSurfaceData>()
            .map(|data| data.lock().unwrap().initial_configure_sent)
            .unwrap_or(false)
    });

    {
        let mut map = layer_map_for_output(&output);
        // Arrange before the initial configure so the size we send
        // respects the client's anchor/size requests.
        map.arrange();
        if !initial_configure_sent
            && let Some(layer) = map.layer_for_surface(surface, WindowSurfaceType::TOPLEVEL)
        {
            layer.layer_surface().send_configure();
        }
    }
    state.sync_usable_area();
    true
}
