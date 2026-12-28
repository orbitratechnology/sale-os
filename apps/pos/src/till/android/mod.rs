//! What the till asks of Android itself: printers on a cable, and a folder outside the app.

pub mod folder;
pub mod usb;

use nsh::jni::JNIEnv;
use nsh::jni::errors::{Error, Result as Jni};
use nsh::jni::objects::JObject;

fn application<'a>(env: &mut JNIEnv<'a>) -> Jni<JObject<'a>> {
    let app = env
        .call_static_method(
            "android/app/ActivityThread",
            "currentApplication",
            "()Landroid/app/Application;",
            &[],
        )?
        .l()?;
    if app.is_null() {
        return Err(Error::NullPtr("the application"));
    }
    Ok(app)
}
