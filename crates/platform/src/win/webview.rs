use anyhow::Result;
use webview2_com::{Microsoft::Web::WebView2::Win32::*, ProcessFailedEventHandler};

fn needs_replacement(kind: COREWEBVIEW2_PROCESS_FAILED_KIND) -> bool {
    matches!(
        kind,
        COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED
            | COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED
    )
}

/// Register once for the lifetime of this control. The callback must not
/// retain the WebView or perform reentrant UI work.
pub fn on_webview_exit(view: &ICoreWebView2, notify: impl Fn() + 'static) -> Result<()> {
    let handler = ProcessFailedEventHandler::create(Box::new(move |_, args| {
        if let Some(args) = args {
            let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
            // SAFETY: WebView2 supplies these arguments on its UI thread.
            unsafe { args.ProcessFailedKind(&mut kind)? };
            if needs_replacement(kind) {
                notify();
            }
        }
        Ok(())
    }));
    let mut token = 0;
    // SAFETY: Called on the owning UI thread. WebView2 retains the handler
    // until the control is closed. The token output is valid for this call.
    unsafe { view.add_ProcessFailed(&handler, &mut token)? };
    Ok(())
}

#[test]
fn replace_only_when_the_main_page_is_lost() {
    assert!(needs_replacement(
        COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED
    ));
    assert!(needs_replacement(
        COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED
    ));
    assert!(!needs_replacement(
        COREWEBVIEW2_PROCESS_FAILED_KIND_GPU_PROCESS_EXITED
    ));
    assert!(!needs_replacement(
        COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE
    ));
    assert!(!needs_replacement(
        COREWEBVIEW2_PROCESS_FAILED_KIND_FRAME_RENDER_PROCESS_EXITED
    ));
}
