//! The card-data check of `pos_runtime::card_guard` in front of every IPC command (E19-T05),
//! before arguments are even deserialized.

use pos_runtime::card_guard::{find, refusal};

/// Wraps the command handler with the check.
pub fn guard<R: tauri::Runtime>(
    inner: impl Fn(tauri::ipc::Invoke<R>) -> bool + Send + Sync + 'static,
) -> impl Fn(tauri::ipc::Invoke<R>) -> bool + Send + Sync + 'static {
    move |invoke: tauri::ipc::Invoke<R>| {
        if let tauri::ipc::InvokeBody::Json(args) = invoke.message.payload()
            && let Some(path) = find(args)
        {
            let e = refusal(invoke.message.command(), &path);
            invoke.resolver.reject(e);
            return true;
        }
        inner(invoke)
    }
}
