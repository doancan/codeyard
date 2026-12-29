#!/usr/bin/env bash
# Check that the patches under vendor/ are still in place (table in vendor/gpui/PATCHES.md).
#   scripts/check-gpui-patches.sh
# Goes red when a GPUI upgrade drops a patch. A new patch gets an entry here and in PATCHES.md.
set -euo pipefail
cd "$(dirname "$0")/.."
fail=0
need() { # file pattern description
  if grep -Eq -- "$2" "$1"; then echo "ok   $1: $3"; else echo "FAIL $1: missing patch '$3' (pattern: $2)"; fail=1; fi
}
absent() { # file pattern description
  if grep -Eq -- "$2" "$1"; then echo "FAIL $1: unpatched '$3' is back (pattern: $2)"; fail=1; else echo "ok   $1: no $3"; fi
}
need vendor/gpui/Cargo.toml '^\[lints\.rust\]$' "[lints.rust] section"
need vendor/gpui/Cargo.toml '^warnings = "allow"$' "warnings = \"allow\""
need vendor/gpui/Cargo.toml '^version = "=0\.9\.2"$' "Taffy patch with fixed grid dependency"
need vendor/gpui/src/platform.rs 'crate::swap_rgba_pa_to_bgra\(pixel\)' "SVG image channels and alpha match raster images"
need vendor/gpui/src/platform.rs 'pub async fn read_credentials_noninteractive' "headless platform credential read"
need vendor/gpui/src/platform/mac/platform.rs 'SecKeychainSetUserInteractionAllowed\(0\)' "headless macOS credential UI disabled"
need vendor/gpui/src/platform/linux/platform.rs 'collection\.is_locked\(\)\.await\?' "headless Linux credential collection must already be unlocked"
need vendor/gpui/src/elements/text.rs 'let Some\(mouse_down_index\) = mouse_down_on_up.take\(\)' "link click handlers share press state and clear cancellation"
need vendor/gpui/src/elements/text.rs '&& truncate_width == text_layout\.truncate_width' "text cut with an ellipsis is measured again when its width becomes known"
need vendor/gpui/src/elements/text.rs 'let mut runs = runs\.clone\(\);' "text cut with an ellipsis starts from the runs of the whole text on every measurement"
need vendor/gpui/src/elements/anchored.rs 'SwitchAnchorWithMargin\(Edges<Pixels>\)' "anchored switches its corner inside a margin (menus open upward near the bottom)"
need vendor/gpui/src/elements/div.rs 'Some\(ActiveTooltip::WaitingForShow \{ \.\. \}\) => true,' "a press cancels a tooltip still waiting to show"
need vendor/gpui/src/app/test_context.rs 'pub fn tooltip_shown\(' "test support: whether the last frame drew a tooltip"
need vendor/gpui/src/platform/windows/clipboard.rs 'format == CF_DIB\.0 as u32 \|\| format == CF_DIBV5\.0 as u32' "Windows DIB clipboard image formats"
need vendor/gpui/src/platform/windows/clipboard.rs 'fn dib_to_png\(' "bounded Windows DIB to PNG conversion"
need vendor/gpui/src/platform/windows/events.rs 'modifiers.control \|\| altgr,' "AltGr characters in key_char (Windows)"
need vendor/gpui/src/platform/windows/events.rs '!self\.take_accent\(handle\)' "Enter, Backspace and Escape after a lone dead key (Windows)"
need vendor/gpui/src/platform/mac/events.rs 'mods \|= ALPHA_LOCK_MOD' "key_char follows Caps Lock"
need vendor/gpui/src/platform/mac/dispatcher.rs 'let queue = timer_queue\(\);' "timers fire while every background thread is blocked"
need vendor/gpui/src/platform/mac/metal_renderer.rs 'set_maximum_drawable_count\(2\)' "drawable count 2"
absent vendor/gpui/src/platform/mac/metal_renderer.rs 'set_maximum_drawable_count\(3\)' "drawable count 3"
need vendor/gpui/src/window.rs '^pub struct DispatchEventResult' "pub DispatchEventResult"
need vendor/gpui/src/gpui.rs '^pub use svg_renderer::\*;' "SvgRenderer and SvgSize are public"
need vendor/gpui/src/svg_renderer.rs 'pub fn restricted\(&self\)' "SvgRenderer::restricted (no image hrefs for the image viewer)"
need vendor/gpui/src/app.rs 'SvgRenderer::new\(asset_source(\.clone\(\))?\)\.restricted\(\)' "the shared SvgRenderer is restricted (Markdown and extension pictures cannot pull in other files)"
need vendor/gpui/src/ui_scale.rs 'pub fn to_logical\(self, ui_scale: f32\)' "interface scale input conversion"
need vendor/gpui/src/app.rs 'debug_assert!\(window.is_some\(\), "attempted to read a window that is already on the stack"\);' "reading a window from inside its own update is an error, not an abort, in release builds"
absent vendor/gpui/src/app.rs '\.expect\("attempted to read a window that is already on the stack"\)' "abort on reading a window from inside its own update"
need vendor/gpui/src/app.rs 'pub fn set_ui_scale\(&mut self, scale: f32\)' "App::set_ui_scale"
need vendor/gpui/src/window.rs 'let event = event.to_logical\(window.ui_scale\);' "platform input converted to logical pixels"
need vendor/gpui/src/window.rs 'self.sync_ui_scale\(cx\);' "interface scale applied before each frame"
need vendor/gpui/src/window.rs 'platform_window.scale_factor\(\) \* self.ui_scale' "display scale combined with interface scale"
need vendor/gpui/src/platform.rs 'ui_bounds_to_platform\(bounds, window.ui_scale\(\)\)' "IME bounds in platform points"
need vendor/gpui/src/window.rs '\.set_client_inset\(crate::ui_to_platform\(inset, scale\)\)' "client inset re-sent after a scale change"
need vendor/gpui/src/text_system.rs 'if raster_bounds.len\(\) >= MAX_RASTER_BOUNDS' "bounded glyph raster bounds cache"
absent vendor/gpui/src/window.rs '^pub\(crate\) struct DispatchEventResult' "pub(crate) DispatchEventResult"
need vendor/xattr/src/sys/mod.rs 'libc::ENODATA' "Linux ENODATA instead of ENOATTR (xattr)"
absent vendor/xattr/src/sys/linux_macos/macos.rs 'uint32_t' "deprecated libc::uint32_t (xattr)"
# The root Cargo.toml uses the patches, and the version is pinned.
need Cargo.toml '^gpui = \{ path = "vendor/gpui" \}' "[patch.crates-io] gpui"
need Cargo.toml '^xattr = \{ path = "vendor/xattr" \}' "[patch.crates-io] xattr"
need vendor/gpui/src/window.rs 'pub fn place_window_at\(&self, frame: \[f64; 5\]\)' "Window::place_window_at / hide_window for project switching"
need vendor/gpui/src/platform/mac/window.rs 'msg_send!\[window, orderOut: nil\]' "macOS order_out hides a project window"
want=$(sed -n 's/^version = "\(.*\)"/\1/p' vendor/gpui/Cargo.toml | head -1)
need vendor/gpui/PATCHES.md "^# gpui $want," "PATCHES.md title names gpui $want"
need vendor/gpui/build.rs 'GPUI_PRECOMPILED_SHADERS' "precompiled Windows shaders for cross builds"
need vendor/gpui/Cargo.toml '^\[build-dependencies\.embed-resource\]$' "resource compiler available on cross hosts"
exit $fail
