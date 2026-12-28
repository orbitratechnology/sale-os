//! A folder the user picks for the second copies of backups: on a USB stick, an SD card or in
//! the device's own storage. Android gives an app no path to it, only documents it is asked for
//! by address, and remembers what the user allowed.
//!
//! Android itself refuses the top of the device's storage and the Download folder.

use super::application;
use nsh::activity::{self, ActivityError, ActivityResult, RESULT_OK};
use nsh::jni::JNIEnv;
use nsh::jni::errors::{Error, Result as Jni};
use nsh::jni::objects::{JByteArray, JObject, JString, JThrowable, JValue};
use pos_runtime::{Chosen, FolderFile, PhoneFolder, Place};
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::Path;
use std::pin::Pin;

const TREE: &str = "android.intent.action.OPEN_DOCUMENT_TREE";
const CONTRACT: &str = "android/provider/DocumentsContract";
// `Intent`: read, write, and keep both after a restart.
const READ_WRITE: i32 = 1 | 2;
const LASTING: i32 = 64;
/// Keeps every name as it is given.
const ANY_KIND: &str = "application/octet-stream";
const CHUNK: usize = 64 * 1024;

/// Without the borrows its own type would carry.
type Answer = Pin<Box<dyn Future<Output = Result<ActivityResult, ActivityError>> + Send>>;

#[derive(Debug)]
pub struct AndroidFolder;

struct Document {
    id: String,
    name: String,
    size: u64,
}

/// Runs `work`, and tells what Java threw in its own words.
fn java<T>(work: impl FnOnce(&mut JNIEnv<'_>) -> Result<T, Failure>) -> io::Result<T> {
    let mut failed = None;
    let done = nsh::with_env(|env| match work(env) {
        Ok(done) => Ok(Some(done)),
        Err(Failure::File(e)) => {
            failed = Some(e);
            Ok(None)
        }
        Err(Failure::Java(Error::JavaException)) => {
            failed = Some(io::Error::other(thrown(env)));
            Ok(None)
        }
        Err(Failure::Java(e)) => Err(e),
    });
    match (done, failed) {
        (_, Some(e)) => Err(e),
        (Ok(Some(done)), None) => Ok(done),
        (Ok(None), None) => Err(io::Error::other("no answer")),
        (Err(e), None) => Err(io::Error::other(e.to_string())),
    }
}

enum Failure {
    Java(Error),
    File(io::Error),
}

impl From<Error> for Failure {
    fn from(e: Error) -> Self {
        Self::Java(e)
    }
}

impl From<io::Error> for Failure {
    fn from(e: io::Error) -> Self {
        Self::File(e)
    }
}

/// Takes what was thrown, so that Java can be called again.
fn thrown(env: &mut JNIEnv<'_>) -> String {
    let said = env.exception_occurred().and_then(|e: JThrowable<'_>| {
        env.exception_clear()?;
        words(env, &e, "getMessage")
    });
    let _ = env.exception_clear();
    match said {
        Ok(Some(said)) if !said.is_empty() => said,
        _ => "Android could not open the folder".to_owned(),
    }
}

fn words(env: &mut JNIEnv<'_>, of: &JObject<'_>, method: &str) -> Jni<Option<String>> {
    let said = env.call_method(of, method, "()Ljava/lang/String;", &[])?.l()?;
    string(env, said)
}

fn string(env: &mut JNIEnv<'_>, said: JObject<'_>) -> Jni<Option<String>> {
    if said.is_null() {
        return Ok(None);
    }
    let said = JString::from(said);
    let said = env.get_string(&said)?;
    Ok(Some(said.into()))
}

fn resolver<'a>(env: &mut JNIEnv<'a>) -> Jni<JObject<'a>> {
    let context = application(env)?;
    env.call_method(
        &context,
        "getContentResolver",
        "()Landroid/content/ContentResolver;",
        &[],
    )?
    .l()
}

fn address<'a>(env: &mut JNIEnv<'a>, key: &str) -> Jni<JObject<'a>> {
    let key = env.new_string(key)?;
    env.call_static_method(
        "android/net/Uri",
        "parse",
        "(Ljava/lang/String;)Landroid/net/Uri;",
        &[JValue::Object(&key)],
    )?
    .l()
}

/// The folder's own document.
fn top(env: &mut JNIEnv<'_>, tree: &JObject<'_>) -> Jni<String> {
    let id = env
        .call_static_method(
            CONTRACT,
            "getTreeDocumentId",
            "(Landroid/net/Uri;)Ljava/lang/String;",
            &[JValue::Object(tree)],
        )?
        .l()?;
    string(env, id)?.ok_or(Error::NullPtr("the folder"))
}

/// The address of document `id`, or with `buildChildDocumentsUriUsingTree` of what is in it.
fn within<'a>(env: &mut JNIEnv<'a>, build: &str, tree: &JObject<'_>, id: &str) -> Jni<JObject<'a>> {
    let id = env.new_string(id)?;
    env.call_static_method(
        CONTRACT,
        build,
        "(Landroid/net/Uri;Ljava/lang/String;)Landroid/net/Uri;",
        &[JValue::Object(tree), JValue::Object(&id)],
    )?
    .l()
}

fn document<'a>(env: &mut JNIEnv<'a>, tree: &JObject<'_>, id: &str) -> Jni<JObject<'a>> {
    within(env, "buildDocumentUriUsingTree", tree, id)
}

/// What Android tells of the documents at `uri`.
fn query(env: &mut JNIEnv<'_>, uri: &JObject<'_>) -> Result<Vec<Document>, Failure> {
    let resolver = resolver(env)?;
    let columns = env.new_object_array(3, "java/lang/String", JObject::null())?;
    for (at, column) in ["document_id", "_display_name", "_size"].into_iter().enumerate() {
        let column = env.new_string(column)?;
        env.set_object_array_element(&columns, i32::try_from(at).unwrap_or(0), &column)?;
    }
    let none = JObject::null();
    let rows = env
        .call_method(
            &resolver,
            "query",
            "(Landroid/net/Uri;[Ljava/lang/String;Ljava/lang/String;[Ljava/lang/String;Ljava/lang/String;)Landroid/database/Cursor;",
            &[
                JValue::Object(uri),
                JValue::Object(&columns),
                JValue::Object(&none),
                JValue::Object(&none),
                JValue::Object(&none),
            ],
        )?
        .l()?;
    if rows.is_null() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "the folder is not there").into());
    }
    closing(env, &rows, |env| {
        let mut all = Vec::new();
        while env.call_method(&rows, "moveToNext", "()Z", &[])?.z()? {
            let one = env.with_local_frame(8, |env| -> Jni<Option<Document>> {
                let mut cell = |at: i32| {
                    let said = env
                        .call_method(&rows, "getString", "(I)Ljava/lang/String;", &[JValue::Int(at)])?
                        .l()?;
                    string(env, said)
                };
                let (id, name) = (cell(0)?, cell(1)?);
                let size = env
                    .call_method(&rows, "getLong", "(I)J", &[JValue::Int(2)])?
                    .j()?;
                Ok(id.zip(name).map(|(id, name)| Document {
                    id,
                    name,
                    size: u64::try_from(size).unwrap_or(0),
                }))
            })?;
            all.extend(one);
        }
        Ok(all)
    })
}

/// Closes `what` after `work`, also when that failed. What failed first is told.
fn closing<T>(
    env: &mut JNIEnv<'_>,
    what: &JObject<'_>,
    work: impl FnOnce(&mut JNIEnv<'_>) -> Result<T, Failure>,
) -> Result<T, Failure> {
    let done = match work(env) {
        // Nothing can be called while something thrown is waiting.
        Err(Failure::Java(Error::JavaException)) => Err(io::Error::other(thrown(env)).into()),
        done => done,
    };
    let closed = env.call_method(what, "close", "()V", &[]);
    if done.is_err() {
        let _ = env.exception_clear();
        return done;
    }
    closed?;
    done
}

fn inside(env: &mut JNIEnv<'_>, tree: &JObject<'_>) -> Result<Vec<Document>, Failure> {
    let id = top(env, tree)?;
    let children = within(env, "buildChildDocumentsUriUsingTree", tree, &id)?;
    query(env, &children)
}

fn named(env: &mut JNIEnv<'_>, tree: &JObject<'_>, name: &str) -> Result<Vec<Document>, Failure> {
    let mut all = inside(env, tree)?;
    all.retain(|d| d.name == name);
    Ok(all)
}

/// Two may have the same name.
fn delete(env: &mut JNIEnv<'_>, tree: &JObject<'_>, name: &str) -> Result<(), Failure> {
    for old in named(env, tree, name)? {
        let resolver = resolver(env)?;
        let uri = document(env, tree, &old.id)?;
        let gone = env
            .call_static_method(
                CONTRACT,
                "deleteDocument",
                "(Landroid/content/ContentResolver;Landroid/net/Uri;)Z",
                &[JValue::Object(&resolver), JValue::Object(&uri)],
            )?
            .z()?;
        if !gone {
            return Err(io::Error::other(format!("{name} could not be removed")).into());
        }
    }
    Ok(())
}

/// `openInputStream`, or `openOutputStream` over what is there.
fn stream<'a>(
    env: &mut JNIEnv<'a>,
    open: &str,
    kind: &str,
    uri: &JObject<'_>,
) -> Result<JObject<'a>, Failure> {
    let resolver = resolver(env)?;
    let stream = env
        .call_method(
            &resolver,
            open,
            format!("(Landroid/net/Uri;)L{kind};"),
            &[JValue::Object(uri)],
        )?
        .l()?;
    if stream.is_null() {
        return Err(io::Error::other("the file could not be opened").into());
    }
    Ok(stream)
}

fn write(env: &mut JNIEnv<'_>, uri: &JObject<'_>, from: &mut File) -> Result<(), Failure> {
    let out = stream(env, "openOutputStream", "java/io/OutputStream", uri)?;
    closing(env, &out, |env| {
        let mut chunk = vec![0; CHUNK];
        let shared: JByteArray<'_> = env.new_byte_array(i32::try_from(CHUNK).unwrap_or(i32::MAX))?;
        loop {
            let n = from.read(&mut chunk)?;
            if n == 0 {
                break;
            }
            let signed: Vec<i8> = chunk[..n].iter().map(|b| b.cast_signed()).collect();
            env.set_byte_array_region(&shared, 0, &signed)?;
            env.call_method(
                &out,
                "write",
                "([BII)V",
                &[
                    JValue::Object(&shared),
                    JValue::Int(0),
                    JValue::Int(i32::try_from(n).unwrap_or(0)),
                ],
            )?;
        }
        env.call_method(&out, "flush", "()V", &[])?;
        settle(env, &out)
    })
}

/// Waits until the stick itself has it: people pull sticks out. A cloud drive gives a pipe, for
/// which there is no such thing.
fn settle(env: &mut JNIEnv<'_>, out: &JObject<'_>) -> Result<(), Failure> {
    if !env.is_instance_of(out, "java/io/FileOutputStream")? {
        return Ok(());
    }
    let file = env
        .call_method(out, "getFD", "()Ljava/io/FileDescriptor;", &[])?
        .l()?;
    match env.call_method(&file, "sync", "()V", &[]) {
        Err(Error::JavaException) => {
            tracing::warn!(why = %thrown(env), "the second backup folder does not say when a file is on it");
            Ok(())
        }
        done => Ok(done.map(drop)?),
    }
}

fn read(env: &mut JNIEnv<'_>, uri: &JObject<'_>, to: &mut File) -> Result<(), Failure> {
    let from = stream(env, "openInputStream", "java/io/InputStream", uri)?;
    closing(env, &from, |env| {
        let shared: JByteArray<'_> = env.new_byte_array(i32::try_from(CHUNK).unwrap_or(i32::MAX))?;
        let mut signed = vec![0i8; CHUNK];
        loop {
            let n = env
                .call_method(&from, "read", "([B)I", &[JValue::Object(&shared)])?
                .i()?;
            let Ok(n) = usize::try_from(n) else { break };
            env.get_byte_array_region(&shared, 0, &mut signed[..n])?;
            let bytes: Vec<u8> = signed[..n].iter().map(|b| b.cast_unsigned()).collect();
            to.write_all(&bytes)?;
        }
        Ok(())
    })
}

/// Keeps what the user allowed, and reads the folder's name.
fn keep(env: &mut JNIEnv<'_>, answer: &JObject<'_>) -> Result<Option<Place>, Failure> {
    let tree = env
        .call_method(answer, "getData", "()Landroid/net/Uri;", &[])?
        .l()?;
    if tree.is_null() {
        return Ok(None);
    }
    let resolver = resolver(env)?;
    env.call_method(
        &resolver,
        "takePersistableUriPermission",
        "(Landroid/net/Uri;I)V",
        &[JValue::Object(&tree), JValue::Int(READ_WRITE)],
    )?;
    let key = words(env, &tree, "toString")?.unwrap_or_default();
    let id = top(env, &tree)?;
    let itself = document(env, &tree, &id)?;
    let name = query(env, &itself)?.into_iter().next().map(|d| d.name);
    Ok(Some(Place {
        // `primary:Shop/Backups`, when the folder has no name of its own.
        name: name.filter(|n| !n.is_empty()).unwrap_or(id),
        key,
    }))
}

impl PhoneFolder for AndroidFolder {
    fn choose(&self) -> Chosen {
        Box::pin(async {
            let asked = java(|env| {
                let action = env.new_string(TREE)?;
                let intent = env.new_object(
                    "android/content/Intent",
                    "(Ljava/lang/String;)V",
                    &[JValue::Object(&action)],
                )?;
                env.call_method(
                    &intent,
                    "addFlags",
                    "(I)Landroid/content/Intent;",
                    &[JValue::Int(READ_WRITE | LASTING)],
                )?;
                let answer: Answer = Box::pin(activity::start_for_result(env, &intent));
                Ok(answer)
            })
            .map_err(|e| e.to_string())?;
            let answer = asked.await.map_err(|e| e.to_string())?;
            match answer.data {
                Some(data) if answer.code == RESULT_OK => {
                    java(|env| keep(env, data.as_obj())).map_err(|e| e.to_string())
                }
                _ => Ok(None),
            }
        })
    }

    fn files(&self, place: &Place) -> io::Result<Vec<FolderFile>> {
        let all = java(|env| {
            let tree = address(env, &place.key)?;
            inside(env, &tree)
        })?;
        Ok(all
            .into_iter()
            .map(|d| FolderFile {
                name: d.name,
                size: d.size,
            })
            .collect())
    }

    fn put(&self, place: &Place, name: &str, from: &Path) -> io::Result<()> {
        let mut from = File::open(from)?;
        java(|env| {
            let tree = address(env, &place.key)?;
            // A second one of a name would be called "name (1)".
            delete(env, &tree, name)?;
            let id = top(env, &tree)?;
            let parent = document(env, &tree, &id)?;
            let resolver = resolver(env)?;
            let (kind, called) = (env.new_string(ANY_KIND)?, env.new_string(name)?);
            let made = env
                .call_static_method(
                    CONTRACT,
                    "createDocument",
                    "(Landroid/content/ContentResolver;Landroid/net/Uri;Ljava/lang/String;Ljava/lang/String;)Landroid/net/Uri;",
                    &[
                        JValue::Object(&resolver),
                        JValue::Object(&parent),
                        JValue::Object(&kind),
                        JValue::Object(&called),
                    ],
                )?
                .l()?;
            if made.is_null() {
                return Err(io::Error::other(format!("{name} could not be made")).into());
            }
            write(env, &made, &mut from)
        })
    }

    fn get(&self, place: &Place, name: &str, to: &Path) -> io::Result<()> {
        let mut to = File::create(to)?;
        java(|env| {
            let tree = address(env, &place.key)?;
            let Some(found) = named(env, &tree, name)?.into_iter().next() else {
                return Err(io::Error::new(io::ErrorKind::NotFound, format!("{name} is not there")).into());
            };
            let uri = document(env, &tree, &found.id)?;
            read(env, &uri, &mut to)
        })?;
        to.sync_all()
    }

    fn remove(&self, place: &Place, name: &str) -> io::Result<()> {
        java(|env| {
            let tree = address(env, &place.key)?;
            delete(env, &tree, name)
        })
    }

    fn forget(&self, place: &Place) {
        let done = java(|env| {
            let tree = address(env, &place.key)?;
            let resolver = resolver(env)?;
            env.call_method(
                &resolver,
                "releasePersistableUriPermission",
                "(Landroid/net/Uri;I)V",
                &[JValue::Object(&tree), JValue::Int(READ_WRITE)],
            )?;
            Ok(())
        });
        if let Err(e) = done {
            tracing::warn!(error = %e, "Android still lets the till use the old backup folder");
        }
    }
}
