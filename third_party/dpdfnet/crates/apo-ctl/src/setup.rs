//! Batch setup and restoration requested from Hush.
use super::*;
use std::io::{Read, Seek, SeekFrom};

fn composite(id: &str) -> reg::Res<bool> {
    match reg::open_read(HKEY_LOCAL_MACHINE, &fx_path(id))? {
        Some(k) => Ok(reg::get(&k, &format!("{FX_KEY},15"))?.is_some()),
        None => Ok(false),
    }
}

fn changes(args: &[String], all: &[Endpoint]) -> reg::Res<Vec<(bool, String)>> {
    let mut jobs = Vec::new();
    for arg in args {
        let add = arg.starts_with('+');
        if arg.len() != 39 || (!add && !arg.starts_with('-')) {
            return Err("Invalid microphone selection".into());
        }
        let e = all
            .iter()
            .find(|e| e.id.eq_ignore_ascii_case(&arg[1..]) && (!add || e.state == 1))
            .ok_or("Microphone unavailable. Refresh and try again.")?;
        if jobs.iter().any(|(_, id)| id == &e.id) {
            return Err("Duplicate microphone".into());
        }
        jobs.push((add, e.id.clone()));
    }
    Ok(jobs)
}

pub fn apply(args: &[String]) -> reg::Res<()> {
    require_admin()?;
    let jobs = changes(args, &endpoints()?)?;
    if jobs.is_empty() {
        return Ok(());
    }
    if jobs.iter().any(|j| j.0) {
        let dll = deploy_dll(&default_dll())?;
        prepare_data_dir()?;
        register_com(&dll)?;
    }
    let mut errors = Vec::new();
    for (add, id) in jobs {
        let mut opts = vec!["--endpoint".into(), id.clone(), "--no-restart".into()];
        let result = if add {
            composite(&id).and_then(|c| {
                opts.extend([
                    "--slot".into(),
                    if c { "cefx" } else { "efx" }.into(),
                    "--modes".into(),
                    "default,communications,speech,raw".into(),
                ]);
                install_one(&opts, false)
            })
        } else {
            uninstall(&opts)
        };
        if let Err(e) = result {
            errors.push(format!("{id}: {e}"));
        }
    }
    restart_audio()?;
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("\n"))
    }
}

pub fn verify(args: &[String]) -> reg::Res<()> {
    let ep = resolve_endpoint(args.get(1).ok_or("missing microphone")?)?;
    let offset = std::fs::metadata(LOG_PATH)
        .map(|m| m.len())
        .unwrap_or_default();
    capture::run(
        &ep.id,
        &capture::Opts {
            secs: 1.0,
            raw: false,
            comms: false,
            out: None,
        },
    )?;
    std::thread::sleep(std::time::Duration::from_millis(300));
    let mut log = Vec::new();
    if let Ok(mut f) = std::fs::File::open(LOG_PATH) {
        let _ = f.seek(SeekFrom::Start(offset));
        let _ = f.take(1024 * 1024).read_to_end(&mut log);
    }
    let s = String::from_utf8_lossy(&log);
    if !s.contains("Initialize") && !s.contains("DllGetClassObject") {
        std::process::exit(2);
    }
    Ok(())
}

const AUDIO: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Audio";
const FLAG: &str = "DisableProtectedAudioDG";
const ORIGINAL: &str = "PreviousAudioPolicy";

// Only after the separate consent dialog. Preserve the pre-existing machine setting.
pub fn compat() -> reg::Res<()> {
    require_admin()?;
    let (ours, _) = reg::open_write(HKEY_LOCAL_MACHINE, OUR_KEY, false)?;
    let (audio, _) = reg::open_write(HKEY_LOCAL_MACHINE, AUDIO, false)?;
    if reg::get(&ours, ORIGINAL)?.is_none() {
        let v = reg::get(&audio, FLAG)?;
        if let Some(old) = v {
            if old.ty != REG_DWORD {
                return Err("Unexpected Windows audio policy".into());
            }
            reg::set(&ours, ORIGINAL, REG_DWORD, &old.data)?;
        } else {
            reg::set(&ours, ORIGINAL, REG_NONE, &[])?;
        }
    }
    protected_dg("on")?;
    restart_audio()
}

pub fn remove() -> reg::Res<()> {
    require_admin()?;
    uninstall(&["--all".into(), "--no-restart".into()])?;
    if let Some(k) = reg::open_read(HKEY_LOCAL_MACHINE, OUR_KEY)? {
        if let Some(v) = reg::get(&k, ORIGINAL)? {
            let (audio, _) = reg::open_write(HKEY_LOCAL_MACHINE, AUDIO, false)?;
            if reg::get(&audio, FLAG)?.is_some_and(|a| a.data == reg::dword(1)) {
                if v.ty == REG_NONE {
                    reg::delete(&audio, FLAG)?;
                } else {
                    reg::set(&audio, FLAG, v.ty, &v.data)?;
                }
            }
        }
    }
    reg::delete_tree(HKEY_LOCAL_MACHINE, OUR_KEY)?;
    restart_audio()?;
    if let Ok(dir) = std::fs::read_dir(install_dir()) {
        for entry in dir.flatten() {
            let name = entry.file_name();
            if name == "denoiser_apo.dll"
                || name.to_string_lossy().starts_with("denoiser_apo.dll.old-")
            {
                let _ = std::fs::remove_file(entry.path());
            }
        }
        let _ = std::fs::remove_dir(install_dir());
    }
    Ok(())
}

#[test]
fn batch_only_targets_the_checked_endpoints() {
    let all = [1, 2, 3].map(|i| Endpoint {
        id: format!("{{00000000-0000-0000-0000-{i:012}}}"),
        name: "USB".into(),
        state: 1,
    });
    let a = format!("+{}", all[0].id);
    let b = format!("+{}", all[1].id);
    let c = format!("-{}", all[2].id);
    assert_eq!(
        changes(&[a.clone(), b, c], &all).unwrap(),
        vec![
            (true, all[0].id.clone()),
            (true, all[1].id.clone()),
            (false, all[2].id.clone())
        ]
    );
    assert!(changes(&[a.clone(), a], &all).is_err());
    assert!(changes(&["-all".into()], &all).is_err());
}
