//! Portable input filter. One stream per recording, mono 16 kHz, one hop of latency.
use super::{Denoiser, OrtModel, init_runtime};
use std::{
    ffi::{CStr, c_char},
    path::Path,
    ptr,
};

type Filter = Denoiser<OrtModel>;

fn open(dir: &Path, quality: bool) -> Result<Filter, String> {
    let runtime = if cfg!(target_os = "macos") {
        "libonnxruntime.dylib"
    } else if cfg!(windows) {
        "onnxruntime.dll"
    } else {
        "libonnxruntime.so"
    };
    init_runtime(&dir.join(runtime))?;
    let model = OrtModel::load(&dir.join(if quality {
        "dpdfnet8.onnx"
    } else {
        "dpdfnet2.onnx"
    }))?;
    if model.info().sample_rate != 16000 || model.info().freq_bins != 161 {
        return Err("Unexpected DPDFNet capture format".into());
    }
    Ok(Denoiser::new(model))
}

// The C host owns the handle. It serializes reset, processing and destruction.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn hush_filter_open(dir: *const c_char, quality: i32) -> *mut Filter {
    if dir.is_null() {
        return ptr::null_mut();
    }
    let Ok(dir) = unsafe { CStr::from_ptr(dir) }.to_str() else {
        return ptr::null_mut();
    };
    match open(Path::new(dir), quality != 0) {
        Ok(filter) => Box::into_raw(Box::new(filter)),
        Err(e) => {
            eprintln!("Hush noise suppression: {e}");
            ptr::null_mut()
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn hush_filter_reset(f: *mut Filter, mix: i32) {
    let Some(f) = (unsafe { f.as_mut() }) else {
        return;
    };
    f.reset();
    f.set_mix(mix as f32 / 100.0);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn hush_filter_hop(
    f: *mut Filter,
    input: *const f32,
    out: *mut f32,
) -> i32 {
    let Some(f) = (unsafe { f.as_mut() }) else {
        return -1;
    };
    if input.is_null() || out.is_null() {
        return -1;
    }
    let input = unsafe { std::slice::from_raw_parts(input, 160) };
    let out = unsafe { std::slice::from_raw_parts_mut(out, 160) };
    match f.process_hop(input, out) {
        Ok(ready) if out.iter().all(|x| x.is_finite()) => i32::from(ready),
        _ => -1,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn hush_filter_free(f: *mut Filter) {
    if !f.is_null() {
        drop(unsafe { Box::from_raw(f) });
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn hush_filter_shutdown() {
    super::shutdown_runtime();
}

#[test]
fn capture_models() {
    let Some(dir) = std::env::var_os("HUSH_TEST_NOISE") else {
        return;
    };
    for quality in [false, true] {
        let mut f = open(Path::new(&dir), quality).unwrap();
        let mut samples = [0.0; 160];
        let mut out = [0.0; 160];
        let mut total = 0.0;
        for frame in 0..50 {
            for (i, x) in samples.iter_mut().enumerate() {
                *x = 0.22 * (0.12 * (frame * 160 + i) as f32).sin();
            }
            assert_eq!(
                unsafe { hush_filter_hop(&mut f, samples.as_ptr(), out.as_mut_ptr()) },
                i32::from(frame != 0)
            );
            total += out.iter().map(|v| v.abs()).sum::<f32>();
        }
        assert!(total > 0.0 && total < 2000.0);
    }
    super::shutdown_runtime();
}
