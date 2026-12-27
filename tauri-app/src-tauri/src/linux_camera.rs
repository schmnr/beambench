//! Camera access for the Linux window.
//!
//! macOS and Windows ask the user themselves. WebKitGTK refuses every camera
//! request that the program does not answer, so live view could not start.

use webkit2gtk::glib::prelude::Cast;
use webkit2gtk::{
    DeviceInfoPermissionRequest, PermissionRequest, PermissionRequestExt, SettingsExt,
    UserMediaPermissionRequest, UserMediaPermissionRequestExt, WebView, WebViewExt,
};

/// Lets the page list the cameras and open one. A microphone, the screen and
/// everything else stay refused. The window only ever shows Beam Bench's own
/// page, which opens a camera only when asked to.
pub fn allow_camera(webview: &WebView) {
    if let Some(settings) = WebViewExt::settings(webview) {
        settings.set_enable_media_stream(true);
    }
    webview.connect_permission_request(|_, request| answer(request));
}

/// Whether the request was answered. An unanswered one is refused by WebKit.
fn answer(request: &PermissionRequest) -> bool {
    let camera_only = request
        .downcast_ref::<UserMediaPermissionRequest>()
        .is_some_and(|media| media.is_for_video_device() && !media.is_for_audio_device());
    let camera_list = request
        .downcast_ref::<DeviceInfoPermissionRequest>()
        .is_some();
    if camera_only || camera_list {
        request.allow();
        return true;
    }
    false
}
