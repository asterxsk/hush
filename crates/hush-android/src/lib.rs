use hush_core::{
    engine::{self, InferErr, ModelLoadState},
    history,
    models::{self, DownloadProgress, LoadedModel},
    settings::{ModelUnloadTimeout, Settings},
    text_cleanup::clean_transcript,
};
use jni::{
    JNIEnv,
    objects::{JClass, JFloatArray, JObject, JString, JValue},
    sys::{jboolean, jfloatArray, jlong, jstring},
};
use serde_json::json;
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};
use transcribe_engine::{Backend, CancelToken, Model, ModelOptions};

#[derive(Default)]
struct Runtime {
    app_data_dir: PathBuf,
    vad_path: Option<PathBuf>,
    vad: Option<Model>,
    loaded: Option<LoadedModel>,
    state: ModelLoadState,
    last_used: Option<Instant>,
    timeout: Option<std::time::Duration>,
}
static RUNTIME: OnceLock<Mutex<Runtime>> = OnceLock::new();
static ACTIVE: Mutex<Option<CancelToken>> = Mutex::new(None);
static DOWNLOAD: OnceLock<Arc<AtomicBool>> = OnceLock::new();
static DOWNLOAD_BUSY: AtomicBool = AtomicBool::new(false);
fn runtime() -> &'static Mutex<Runtime> {
    RUNTIME.get_or_init(|| Mutex::new(Runtime::default()))
}
fn string(env: &mut JNIEnv, s: JString) -> Result<String, String> {
    env.get_string(&s)
        .map(Into::into)
        .map_err(|e| e.to_string())
}
fn pcm(env: &JNIEnv, a: &JFloatArray) -> Result<Vec<f32>, String> {
    let n = env.get_array_length(a).map_err(|e| e.to_string())?;
    let mut v = vec![0.; n as usize];
    env.get_float_array_region(a, 0, &mut v)
        .map_err(|e| e.to_string())?;
    Ok(v)
}
fn settings(raw: &str) -> Result<Settings, String> {
    serde_json::from_str(raw).map_err(|e| format!("Invalid settings: {e}"))
}
fn ensure_loaded(rt: &mut Runtime, path: PathBuf, device: &str) -> Result<(), String> {
    if !matches!(device, "cpu" | "auto") {
        let error = "Android v1 supports CPU inference only".to_string();
        rt.state = ModelLoadState {
            status: "error".into(),
            error: Some(error.clone()),
            ..Default::default()
        };
        return Err(error);
    }
    if rt.loaded.as_ref().is_some_and(|m| m.path == path) {
        return Ok(());
    }
    rt.loaded = None;
    match models::load_model_sync(&path, "cpu") {
        Ok(m) => {
            rt.state = engine::loaded_to_state(&m);
            rt.loaded = Some(m);
            rt.last_used = Some(Instant::now());
            Ok(())
        }
        Err(e) => {
            rt.state = ModelLoadState {
                status: "error".into(),
                filename: path.file_name().map(|n| n.to_string_lossy().into()),
                error: Some(e.clone()),
                ..Default::default()
            };
            Err(e)
        }
    }
}
fn unload(rt: &mut Runtime) {
    rt.loaded = None;
    rt.state = ModelLoadState {
        status: "unloaded".into(),
        ..Default::default()
    };
}
fn output(env: &JNIEnv, value: String) -> jstring {
    env.new_string(value)
        .map_or(std::ptr::null_mut(), |v| v.into_raw())
}
fn guarded(f: impl FnOnce() -> Result<String, String>) -> String {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(Ok(s)) => s,
        Ok(Err(e)) => json!({"ok":false, "error":e}).to_string(),
        Err(_) => json!({"ok":false, "error":"Native runtime panic"}).to_string(),
    }
}
macro_rules! text_jni {
    ($name:ident ($env:ident $(, $arg:ident : $ty:ty)*) $body:block) => {
        #[allow(unused_mut, unused_variables)]
        #[unsafe(no_mangle)]
        pub extern "system" fn $name(mut $env: JNIEnv, _class: JClass, $($arg:$ty),*) -> jstring {
            let result = guarded(|| -> Result<String,String> { $body });
            output(&$env, result)
        }
    }
}
text_jni!(Java_com_asterxsk_hush_nativebridge_HushNative_initRuntime(env, app: JString, vad: JString) {
    #[cfg(target_os="android")]
    android_logger::init_once(android_logger::Config::default().with_tag("HushNative").with_max_level(log::LevelFilter::Info));
    let app = PathBuf::from(string(&mut env, app)?);
    std::fs::create_dir_all(&app).map_err(|e| e.to_string())?;
    let vad = if vad.is_null() { None } else { Some(PathBuf::from(string(&mut env, vad)?)) };
    let mut rt = runtime().lock().map_err(|e| e.to_string())?;
    rt.app_data_dir = app; rt.vad_path = vad.clone();
    rt.vad = vad.filter(|p| p.is_file()).and_then(|p| Model::load_with(p, &ModelOptions { backend: Backend::Cpu, device: None, no_mmap: false }).ok());
    static WATCHDOG: OnceLock<()> = OnceLock::new();
    WATCHDOG.get_or_init(|| { std::thread::spawn(|| loop {
        std::thread::sleep(std::time::Duration::from_secs(5));
        if let Ok(mut rt) = runtime().try_lock() {
            if rt.timeout.zip(rt.last_used).is_some_and(|(t,last)| last.elapsed() >= t) { unload(&mut rt); }
        }
    }); });
    Ok(json!({"ok":true,"engine_version":transcribe_engine::version(),"has_silero_vad":rt.vad.is_some()}).to_string())
});
text_jni!(Java_com_asterxsk_hush_nativebridge_HushNative_getRecommendedModelInfo(env) {
    Ok(json!({"filename":models::RECOMMENDED_MODEL_FILENAME,"display_name":models::RECOMMENDED_MODEL_DISPLAY,"url":models::RECOMMENDED_MODEL_URL,"size_bytes":models::RECOMMENDED_MODEL_BYTES,"sha256":models::RECOMMENDED_MODEL_SHA256}).to_string())
});
text_jni!(Java_com_asterxsk_hush_nativebridge_HushNative_scanModels(env, dir:JString) {
    Ok(serde_json::to_string(&models::scan_models_dir(&PathBuf::from(string(&mut env,dir)?))).map_err(|e|e.to_string())?)
});
text_jni!(Java_com_asterxsk_hush_nativebridge_HushNative_loadModel(env, path:JString, device:JString) {
    let path = PathBuf::from(string(&mut env,path)?); let device = string(&mut env,device)?;
    let mut rt=runtime().lock().map_err(|e|e.to_string())?;
    let _ = ensure_loaded(&mut rt,path,&device);
    Ok(serde_json::to_string(&rt.state).map_err(|e|e.to_string())?)
});
text_jni!(Java_com_asterxsk_hush_nativebridge_HushNative_getModelState(env) {
    Ok(serde_json::to_string(&runtime().lock().map_err(|e|e.to_string())?.state).map_err(|e|e.to_string())?)
});
text_jni!(Java_com_asterxsk_hush_nativebridge_HushNative_cleanTranscript(env, raw:JString, config:JString) {
    Ok(clean_transcript(&string(&mut env,raw)?, &settings(&string(&mut env,config)?)?))
});
struct ActiveGuard;
impl Drop for ActiveGuard {
    fn drop(&mut self) {
        if let Ok(mut active) = ACTIVE.lock() {
            *active = None;
        }
    }
}
text_jni!(Java_com_asterxsk_hush_nativebridge_HushNative_transcribePcm(env, audio:JFloatArray, _duration:jlong, config:JString, path:JString) {
    let audio=pcm(&env,&audio)?;
    if audio.iter().any(|v| !v.is_finite()) { return Err("PCM contains non-finite samples".into()); }
    let config=settings(&string(&mut env,config)?)?;
    let path=PathBuf::from(string(&mut env,path)?);
    let cancel=CancelToken::new();
    { let mut active=ACTIVE.lock().map_err(|e|e.to_string())?;
      if active.is_some() { return Err("Transcription already active".into()); }
      *active=Some(cancel.clone()); }
    let _guard=ActiveGuard;
    let result=(|| -> Result<serde_json::Value,String> {
        let mut rt=runtime().lock().map_err(|e|e.to_string())?;
        if cancel.is_cancelled() { return Err("Transcription cancelled".into()); }
        ensure_loaded(&mut rt,path,&config.compute_device)?;
        let filtered=if config.vad_enabled { engine::extract_speech_pcm(&audio,rt.vad.as_ref(),&cancel) } else { Some(audio) };
        let loaded=rt.loaded.as_ref().ok_or("No loaded model")?;
        let model_name=loaded.filename.clone();
        let outcome=if cancel.is_cancelled() { Err(InferErr::Cancelled) } else if let Some(audio)=filtered {
            engine::run_asr_inference(loaded,&audio,&config,&cancel)
        } else { Ok((String::new(),None)) };
        rt.last_used=Some(Instant::now()); rt.timeout=config.model_unload_timeout.as_duration();
        if config.model_unload_timeout == ModelUnloadTimeout::Immediately { unload(&mut rt); }
        let (raw,language)=outcome.map_err(|e|match e { InferErr::Cancelled=>"Transcription cancelled".into(), InferErr::Failed(e)=>e })?;
        Ok(json!({"ok":true,"raw_text":raw,"cleaned_text":clean_transcript(&raw,&config),"model_name":model_name,"language":language}))
    })();
    Ok(match result { Ok(v)=>v,Err(e)=>json!({"ok":false,"cancelled":cancel.is_cancelled(),"error":e}) }.to_string())
});
struct DownloadGuard;
impl Drop for DownloadGuard {
    fn drop(&mut self) {
        DOWNLOAD_BUSY.store(false, Ordering::Release);
    }
}
text_jni!(Java_com_asterxsk_hush_nativebridge_HushNative_downloadRecommendedModel(env, dir:JString, listener:JObject) {
    let dir=PathBuf::from(string(&mut env,dir)?);
    if DOWNLOAD_BUSY.swap(true,Ordering::AcqRel) { return Err("Download already active".into()); }
    let _guard=DownloadGuard;
    let cancel=DOWNLOAD.get_or_init(||Arc::new(AtomicBool::new(false))).clone(); cancel.store(false,Ordering::Relaxed);
    let mut result=Err("Download did not finish".to_string());
    models::download_recommended_model(dir,cancel.clone(),|progress|match progress {
        DownloadProgress::Done(r)=>result=r,
        DownloadProgress::Tick{received,total,bytes_per_sec,stage}=>{
            if !listener.is_null() {
                let call=env.with_local_frame(4,|env| {
                    let stage=JObject::from(env.new_string(stage)?);
                    env.call_method(&listener,"onProgress","(JJJLjava/lang/String;)V",
                        &[JValue::Long(received as i64),JValue::Long(total as i64),JValue::Long(bytes_per_sec as i64),JValue::Object(&stage)])?;
                    Ok::<(),jni::errors::Error>(())
                });
                if call.is_err() { let _=env.exception_clear(); cancel.store(true,Ordering::Relaxed); }
            }
        }
    });
    Ok(match result { Ok(path)=>json!({"ok":true,"path":path,"filename":models::RECOMMENDED_MODEL_FILENAME}),
        Err(e)=>json!({"ok":false,"cancelled":cancel.load(Ordering::Relaxed),"error":e}) }.to_string())
});
macro_rules! bool_jni {
    ($name:ident ($env:ident $(, $arg:ident:$ty:ty)*) $body:block) => {
        #[allow(unused_mut, unused_variables)]
        #[unsafe(no_mangle)]
        pub extern "system" fn $name(mut $env:JNIEnv,_class:JClass,$($arg:$ty),*) -> jboolean {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<(),String> {$body})).is_ok_and(|r|r.is_ok()) as jboolean
        }
    }
}
bool_jni!(Java_com_asterxsk_hush_nativebridge_HushNative_unloadModel(env) {
    unload(&mut *runtime().lock().map_err(|e|e.to_string())?); Ok(())
});
bool_jni!(Java_com_asterxsk_hush_nativebridge_HushNative_cancelTranscription(env) {
    if let Some(token)=ACTIVE.lock().map_err(|e|e.to_string())?.as_ref() { token.cancel(); } Ok(())
});
bool_jni!(Java_com_asterxsk_hush_nativebridge_HushNative_cancelDownload(env) {
    DOWNLOAD.get_or_init(||Arc::new(AtomicBool::new(false))).store(true,Ordering::Relaxed); Ok(())
});
bool_jni!(Java_com_asterxsk_hush_nativebridge_HushNative_writeWav16k(env, path:JString, audio:JFloatArray) {
    history::write_wav_16k(&PathBuf::from(string(&mut env,path)?),&pcm(&env,&audio)?)
});
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_asterxsk_hush_nativebridge_HushNative_readWav16k(
    mut env: JNIEnv,
    _class: JClass,
    path: JString,
) -> jfloatArray {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(
        || -> Result<jfloatArray, String> {
            let audio = history::read_wav_16k(&PathBuf::from(string(&mut env, path)?))?;
            let array = env
                .new_float_array(audio.len().try_into().map_err(|_| "Audio too large")?)
                .map_err(|e| e.to_string())?;
            env.set_float_array_region(&array, 0, &audio)
                .map_err(|e| e.to_string())?;
            Ok(array.into_raw())
        },
    ))
    .ok()
    .and_then(Result::ok)
    .unwrap_or(std::ptr::null_mut())
}
