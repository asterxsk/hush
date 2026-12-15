use hush_core::{
    cleanup::{
        CleanupApiFormat, CleanupError, CleanupInput, CleanupProvider, CleanupProviderConfig,
        CleanupProviderId, CleanupService, CleanupStyle, CleanupTone, CloudCleanupProvider,
        fetch_provider_models, select_catalog_model, test_cleanup_provider,
    },
    cleanup_models::{
        RECOMMENDED_CLEANUP_MODEL_BYTES, RECOMMENDED_CLEANUP_MODEL_DISPLAY,
        RECOMMENDED_CLEANUP_MODEL_FILENAME, RECOMMENDED_CLEANUP_MODEL_LICENSE,
        RECOMMENDED_CLEANUP_MODEL_PUBLISHER, RECOMMENDED_CLEANUP_MODEL_SHA256,
        RECOMMENDED_CLEANUP_MODEL_URL, build_scribekey_prompt, download_recommended_cleanup_model,
        sanitize_local_cleanup_output, supports_scribekey_language,
    },
    engine::{self, InferErr, ModelLoadState},
    history,
    models::{self, DownloadProgress, LoadedModel},
    settings::{ModelUnloadTimeout, Settings},
    stt::transcribe_cloud,
    text_cleanup::{apply_post_cleanup, clean_transcript, run_rules_cleanup},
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
static CLEANUP_DOWNLOAD: OnceLock<Arc<AtomicBool>> = OnceLock::new();
static CLEANUP_DOWNLOAD_BUSY: AtomicBool = AtomicBool::new(false);
static CLEANUP_SERVICE: OnceLock<CleanupService> = OnceLock::new();
fn cleanup_service() -> &'static CleanupService {
    CLEANUP_SERVICE.get_or_init(CleanupService::new)
}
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
text_jni!(Java_com_asterxsk_hush_nativebridge_HushNative_getRecommendedCleanupModelInfo(env) {
    Ok(json!({"filename":RECOMMENDED_CLEANUP_MODEL_FILENAME,"display_name":RECOMMENDED_CLEANUP_MODEL_DISPLAY,"publisher":RECOMMENDED_CLEANUP_MODEL_PUBLISHER,"license":RECOMMENDED_CLEANUP_MODEL_LICENSE,"url":RECOMMENDED_CLEANUP_MODEL_URL,"size_bytes":RECOMMENDED_CLEANUP_MODEL_BYTES,"sha256":RECOMMENDED_CLEANUP_MODEL_SHA256}).to_string())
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
text_jni!(Java_com_asterxsk_hush_nativebridge_HushNative_runRulesCleanup(env, raw:JString, config:JString) {
    Ok(run_rules_cleanup(&string(&mut env,raw)?, &settings(&string(&mut env,config)?)?))
});
text_jni!(Java_com_asterxsk_hush_nativebridge_HushNative_buildLocalCleanupPrompt(env, raw:JString, lang:JString, app:JString, tone:JString) {
    let raw_s = string(&mut env, raw)?;
    let lang_s = if lang.is_null() { None } else { Some(string(&mut env, lang)?).filter(|s| !s.trim().is_empty()) };
    let app_s = if app.is_null() { None } else { Some(string(&mut env, app)?).filter(|s| !s.trim().is_empty()) };
    let tone_s = string(&mut env, tone)?;
    let parsed_tone = match tone_s.trim().to_ascii_lowercase().as_str() {
        "casual" => CleanupTone::Casual,
        "formal" => CleanupTone::Formal,
        _ => CleanupTone::Neutral,
    };
    if !supports_scribekey_language(lang_s.as_deref(), &raw_s) {
        return Ok(json!({"ok":true,"supported":false,"prompt":""}).to_string());
    }
    let input = CleanupInput {
        transcript: raw_s,
        app_name: app_s,
        field_text: None,
        language: lang_s,
        tone: parsed_tone,
        style: CleanupStyle::Preserve,
        custom_prompt: None,
    };
    Ok(json!({"ok":true,"supported":true,"prompt":build_scribekey_prompt(&input)}).to_string())
});
text_jni!(Java_com_asterxsk_hush_nativebridge_HushNative_sanitizeLocalCleanup(env, raw_output:JString, config:JString) {
    let sanitized = sanitize_local_cleanup_output(&string(&mut env, raw_output)?);
    let cfg = settings(&string(&mut env, config)?)?;
    Ok(apply_post_cleanup(&sanitized, &cfg))
});
text_jni!(Java_com_asterxsk_hush_nativebridge_HushNative_cleanWithCloud(env, raw:JString, lang:JString, app:JString, config:JString, keys:JString) {
    let raw_s = string(&mut env, raw)?;
    let lang_s = if lang.is_null() { None } else { Some(string(&mut env, lang)?).filter(|s| !s.trim().is_empty()) };
    let app_s = if app.is_null() { None } else { Some(string(&mut env, app)?).filter(|s| !s.trim().is_empty()) };
    let cfg = settings(&string(&mut env, config)?)?;
    let keys_map: std::collections::HashMap<String, String> = serde_json::from_str(&string(&mut env, keys)?).unwrap_or_default();
    let cancel = CancelToken::new();
    {
        let mut active = ACTIVE.lock().map_err(|e| e.to_string())?;
        *active = Some(cancel.clone());
    }
    let _guard = ActiveGuard;
    let providers: Vec<Box<dyn CleanupProvider>> = cfg
        .cleanup
        .providers
        .iter()
        .filter(|p| p.enabled)
        .filter_map(|p| {
            let key = keys_map.get(p.id.secret_key_name())?.trim().to_string();
            if key.is_empty() { return None; }
            Some(Box::new(CloudCleanupProvider::new(p.clone(), key)) as Box<dyn CleanupProvider>)
        })
        .collect();
    let input = CleanupInput {
        transcript: raw_s,
        app_name: app_s,
        field_text: None,
        language: lang_s,
        tone: cfg.cleanup.tone,
        style: cfg.cleanup.style,
        custom_prompt: (!cfg.cleanup.custom_prompt.trim().is_empty())
            .then(|| cfg.cleanup.custom_prompt.clone()),
    };
    let timeout = std::time::Duration::from_millis(cfg.cleanup.timeout_ms.clamp(500, 30_000));
    match cleanup_service().run_cloud_with_providers(&input, &providers, timeout, &cancel, cfg.filler_word_removal_enabled) {
        Ok(outcome) => {
            let final_text = apply_post_cleanup(&outcome.text, &cfg);
            Ok(json!({"ok":true,"text":final_text,"used_provider":outcome.used_provider,"notice":outcome.notice}).to_string())
        }
        Err(CleanupError::Cancelled) => Ok(json!({"ok":false,"cancelled":true,"error":"Cleanup cancelled"}).to_string()),
        Err(err) => Ok(json!({"ok":false,"cancelled":false,"error":err.display_message()}).to_string()),
    }
});
text_jni!(Java_com_asterxsk_hush_nativebridge_HushNative_fetchProviderModels(env, provider:JString, api_key:JString, api_format:JString, base_url:JString) {
    let provider_s = string(&mut env, provider)?;
    let key_s = string(&mut env, api_key)?;
    let format_s = if api_format.is_null() { String::new() } else { string(&mut env, api_format)? };
    let url_s = if base_url.is_null() { String::new() } else { string(&mut env, base_url)? };
    let pid = CleanupProviderId::parse(&provider_s).ok_or_else(|| "Unsupported provider".to_string())?;
    let cfg = CleanupProviderConfig {
        id: pid,
        enabled: true,
        model: String::new(),
        api_format: CleanupApiFormat::parse(&format_s),
        base_url: url_s,
    };
    match fetch_provider_models(&cfg, &key_s) {
        Ok(models) => {
            let preferred = select_catalog_model(pid, "", &models);
            Ok(json!({"ok":true,"models":models,"selected_model":preferred}).to_string())
        }
        Err(err) => Ok(json!({"ok":false,"error":err}).to_string()),
    }
});
text_jni!(Java_com_asterxsk_hush_nativebridge_HushNative_testCleanupProvider(env, provider:JString, api_key:JString, model:JString, api_format:JString, base_url:JString, timeout_ms:jlong) {
    let provider_s = string(&mut env, provider)?;
    let key_s = string(&mut env, api_key)?;
    let model_s = string(&mut env, model)?;
    let format_s = if api_format.is_null() { String::new() } else { string(&mut env, api_format)? };
    let url_s = if base_url.is_null() { String::new() } else { string(&mut env, base_url)? };
    let pid = CleanupProviderId::parse(&provider_s).ok_or_else(|| "Unsupported provider".to_string())?;
    let cfg = CleanupProviderConfig {
        id: pid,
        enabled: true,
        model: model_s,
        api_format: CleanupApiFormat::parse(&format_s),
        base_url: url_s,
    };
    let res = test_cleanup_provider(&cfg, key_s, timeout_ms.max(1000) as u64);
    if res.ok {
        cleanup_service().reset_provider_state(pid);
    }
    Ok(serde_json::to_string(&res).map_err(|e| e.to_string())?)
});
text_jni!(Java_com_asterxsk_hush_nativebridge_HushNative_transcribeCloudPcm(env, audio:JFloatArray, config:JString, api_key:JString) {
    let audio = pcm(&env, &audio)?;
    if audio.iter().any(|v| !v.is_finite()) { return Err("PCM contains non-finite samples".into()); }
    let cfg = settings(&string(&mut env, config)?)?;
    let key = string(&mut env, api_key)?;
    let cancel = CancelToken::new();
    {
        let mut active = ACTIVE.lock().map_err(|e| e.to_string())?;
        if active.is_some() { return Err("Transcription already active".into()); }
        *active = Some(cancel.clone());
    }
    let _guard = ActiveGuard;
    let filtered = {
        let rt = runtime().lock().map_err(|e| e.to_string())?;
        if cfg.vad_enabled {
            engine::extract_speech_pcm(&audio, rt.vad.as_ref(), &cancel)
        } else {
            Some(audio)
        }
    };
    if cancel.is_cancelled() {
        return Ok(json!({"ok":false,"cancelled":true,"error":"Transcription cancelled"}).to_string());
    }
    let Some(speech) = filtered else {
        return Ok(json!({"ok":true,"raw_text":"","cleaned_text":"","model_name":cfg.stt_provider.model_label(),"language":serde_json::Value::Null}).to_string());
    };
    match transcribe_cloud(cfg.stt_provider, &key, &speech, &cfg.selected_language, cfg.translate_to_english, &cfg.custom_words, &cancel) {
        Ok((raw, language, model_name)) => {
            let cleaned = run_rules_cleanup(&raw, &cfg);
            Ok(json!({"ok":true,"raw_text":raw,"cleaned_text":cleaned,"model_name":model_name,"language":language}).to_string())
        }
        Err(CleanupError::Cancelled) => Ok(json!({"ok":false,"cancelled":true,"error":"Transcription cancelled"}).to_string()),
        Err(err) => Ok(json!({"ok":false,"cancelled":false,"error":err.display_message()}).to_string()),
    }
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
struct CleanupDownloadGuard;
impl Drop for CleanupDownloadGuard {
    fn drop(&mut self) {
        CLEANUP_DOWNLOAD_BUSY.store(false, Ordering::Release);
    }
}
text_jni!(Java_com_asterxsk_hush_nativebridge_HushNative_downloadCleanupModel(env, dir:JString, listener:JObject) {
    let dir=PathBuf::from(string(&mut env,dir)?);
    if CLEANUP_DOWNLOAD_BUSY.swap(true,Ordering::AcqRel) { return Err("Cleanup download already active".into()); }
    let _guard=CleanupDownloadGuard;
    let cancel=CLEANUP_DOWNLOAD.get_or_init(||Arc::new(AtomicBool::new(false))).clone(); cancel.store(false,Ordering::Relaxed);
    let mut result=Err("Download did not finish".to_string());
    download_recommended_cleanup_model(dir,cancel.clone(),|progress|match progress {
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
    Ok(match result { Ok(path)=>json!({"ok":true,"path":path,"filename":RECOMMENDED_CLEANUP_MODEL_FILENAME}),
        Err(e)=>json!({"ok":false,"cancelled":cancel.load(Ordering::Relaxed),"error":e}) }.to_string())
});
bool_jni!(Java_com_asterxsk_hush_nativebridge_HushNative_cancelCleanupDownload(env) {
    CLEANUP_DOWNLOAD.get_or_init(||Arc::new(AtomicBool::new(false))).store(true,Ordering::Relaxed); Ok(())
});
bool_jni!(Java_com_asterxsk_hush_nativebridge_HushNative_resetCleanupProviderState(env, provider:JString) {
    if let Some(pid) = CleanupProviderId::parse(&string(&mut env, provider)?) {
        cleanup_service().reset_provider_state(pid);
    }
    Ok(())
});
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
