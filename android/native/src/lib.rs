//! Joins the shared part to Android. The other side is Core.java.

use highlighter::app::{App, Device};
use highlighter::pen::{Link, Pen, FROM_PEN, NOT_FOUND, SERVICE};
use highlighter::{log::note, model::Model, reader, server::Server, Addresses};
use jni::objects::{GlobalRef, JByteArray, JClass, JObject, JString, JValue};
use jni::sys::{jboolean, jstring};
use jni::{JNIEnv, JavaVM};
use std::ffi::{c_char, c_int, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

const PORT: u16 = 8766;
static PEN: OnceLock<Arc<Pen>> = OnceLock::new();

type Outcome<T> = Result<T, Box<dyn std::error::Error>>;

#[link(name = "log")]
extern "C" {
    fn __android_log_write(priority: c_int, tag: *const c_char, text: *const c_char) -> c_int;
}

fn log(text: &str) {
    if let Ok(text) = CString::new(text.replace('\0', " ")) {
        // SAFETY: both texts end with a zero and outlive the call. 6 means an error.
        unsafe { __android_log_write(6, c"highlighter".as_ptr(), text.as_ptr()) };
    }
}

/// A Java object that any thread can use.
struct Java {
    vm: JavaVM,
    object: GlobalRef,
}

impl Java {
    fn new(env: &JNIEnv, object: JObject) -> jni::errors::Result<Self> {
        Ok(Java { vm: env.get_java_vm()?, object: env.new_global_ref(object)? })
    }

    /// Calls a method with texts, and notes what goes wrong. The answer is a text if gives says so.
    fn call(&self, method: &str, texts: &[Option<&str>], gives: bool) -> Option<String> {
        let mut env = match self.vm.attach_current_thread() {
            Ok(env) => env,
            Err(e) => {
                note(&format!("Crash: {method}: {e}"));
                return None;
            }
        };
        let done = env.with_local_frame(16, |env| -> jni::errors::Result<Option<String>> {
            let mut objects = Vec::new();
            for text in texts {
                objects.push(match text {
                    Some(text) => env.new_string(text)?.into(),
                    None => JObject::null(),
                });
            }
            let values: Vec<JValue> = objects.iter().map(JValue::Object).collect();
            let text = "Ljava/lang/String;";
            let kind = format!("({}){}", text.repeat(texts.len()), if gives { text } else { "V" });
            let answer = env.call_method(&self.object, method, kind, &values)?;
            if !gives {
                return Ok(None);
            }
            let answer = JString::from(answer.l()?);
            Ok(if answer.is_null() { None } else { Some(env.get_string(&answer)?.into()) })
        });
        done.unwrap_or_else(|e| {
            if env.exception_check().unwrap_or(false) {
                let _ = env.exception_describe();
                let _ = env.exception_clear();
            }
            note(&format!("Crash: {method}: {e}"));
            None
        })
    }
}

struct PenLink(Arc<Java>);

impl Link for PenLink {
    fn start(&self) {
        let not_found = NOT_FOUND.replace("phone and computer", "phone");
        self.0.call("start", &[Some(SERVICE), Some(FROM_PEN), Some(&not_found)], false);
    }

    fn stop(&self) {
        self.0.call("stop", &[], false);
    }
}

struct Phone {
    folder: PathBuf,
    store: bool,
    link: Arc<Java>,
    secrets: Java,
}

impl Device for Phone {
    fn kind(&self) -> &'static str {
        "phone"
    }

    fn folder(&self) -> PathBuf {
        self.folder.clone()
    }

    fn store(&self) -> bool {
        self.store
    }

    fn link(&self, pen: &Arc<Pen>) -> Box<dyn Link> {
        let _ = PEN.set(pen.clone());
        Box::new(PenLink(self.link.clone()))
    }

    fn secret(&self, name: &str) -> Option<String> {
        self.secrets.call("get", &[Some(name)], true)
    }

    fn keep(&self, name: &str, value: Option<&str>) {
        self.secrets.call("put", &[Some(name), value], false);
    }
}

/// Runs what Java asked for. What goes wrong becomes a Java exception.
fn guard<T>(env: &mut JNIEnv, otherwise: T, work: impl FnOnce(&mut JNIEnv) -> Outcome<T>) -> T {
    let why = match catch_unwind(AssertUnwindSafe(|| work(env))) {
        Ok(Ok(done)) => return done,
        Ok(Err(e)) => e.to_string(),
        Err(_) => "Something went wrong.".into(),
    };
    if !env.exception_check().unwrap_or(true) {
        let _ = env.throw_new("java/lang/IllegalStateException", why);
    }
    otherwise
}

/// Starts the shared part and gives the address of the app's page.
#[no_mangle]
pub extern "system" fn Java_io_github_perlsowisdom_highlighter_Core_open(
    mut env: JNIEnv, _: JClass, link: JObject, secrets: JObject, folder: JString, libraries: JString, store: jboolean,
) -> jstring {
    highlighter::log::keep_with(log);
    guard(&mut env, std::ptr::null_mut(), |env| {
        let folder = PathBuf::from(String::from(env.get_string(&folder)?));
        std::fs::create_dir_all(&folder)?;
        let libraries = PathBuf::from(String::from(env.get_string(&libraries)?));
        highlighter::use_pdf_library(&libraries.join("libpdfium.so"));
        let (link, secrets) = (Arc::new(Java::new(env, link)?), Java::new(env, secrets)?);
        let app = App::new(Arc::new(Phone { folder, store: store != 0, link, secrets }), Addresses::default());
        // Another app may have that port.
        let server = Server::start(app.clone(), PORT).or_else(|_| Server::start(app, 0))?;
        Ok(env.new_string(server.address())?.into_raw())
    })
}

/// Loads the text recognition.
#[no_mangle]
pub extern "system" fn Java_io_github_perlsowisdom_highlighter_Core_ready(
    mut env: JNIEnv, _: JClass, libraries: JString, model: JByteArray,
) {
    guard(&mut env, (), |env| {
        let libraries = PathBuf::from(String::from(env.get_string(&libraries)?));
        let model = env.convert_byte_array(&model)?;
        // The slower half of a phone's cores would hold the others up.
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get() / 2).clamp(1, 4);
        reader::start(Model::new(&libraries.join("libonnxruntime.so"), &model, threads));
        Ok(())
    })
}

/// Takes in what the pen sent.
#[no_mangle]
pub extern "system" fn Java_io_github_perlsowisdom_highlighter_Core_take(mut env: JNIEnv, _: JClass, data: JByteArray) {
    guard(&mut env, (), |env| {
        let data = env.convert_byte_array(&data)?;
        PEN.get().ok_or("The app hasn't started.")?.take(&data);
        Ok(())
    })
}

/// Says how the connection to the pen is.
#[no_mangle]
pub extern "system" fn Java_io_github_perlsowisdom_highlighter_Core_tell(
    mut env: JNIEnv, _: JClass, state: JString, why: JString,
) {
    guard(&mut env, (), |env| {
        let (state, why) = (String::from(env.get_string(&state)?), String::from(env.get_string(&why)?));
        PEN.get().ok_or("The app hasn't started.")?.tell(&state, &why);
        Ok(())
    })
}
