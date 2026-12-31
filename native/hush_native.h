#ifndef HUSH_NATIVE_H
#define HUSH_NATIVE_H

#include <stdint.h>
#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

/* ---- Hotkey Engine ---- */
#define HUSH_HK_NONE             0
#define HUSH_HK_TRANSCRIBE_DOWN  1
#define HUSH_HK_TRANSCRIBE_UP    2
#define HUSH_HK_CANCEL           3
#define HUSH_HK_PASTE_LAST       4
#define HUSH_HK_CAPTURE_PREVIEW  5
#define HUSH_HK_CAPTURE_DONE     6
#define HUSH_HK_CAPTURE_CANCEL   7
#define HUSH_HK_SOLO_CANCEL      8
#define HUSH_HK_MUTE             9

int32_t hush_mic_mute(int32_t toggle);
void hush_hotkey_set_mute(const char *shortcut);

int32_t hush_hotkey_init(const char* transcribe, const char* cancel, const char* paste_last, int32_t alt_side);
void    hush_hotkey_shutdown(void);
void    hush_hotkey_update(const char* transcribe, const char* cancel, const char* paste_last, int32_t alt_side);
void    hush_hotkey_set_cancel_armed(int32_t armed);
void    hush_hotkey_start_capture(int32_t target);
void    hush_hotkey_stop_capture(void);
int32_t hush_hotkey_is_active(void);
/* Returns event kind (HUSH_HK_*), writes target/time_ms/text if non-null */
int32_t hush_hotkey_poll(int32_t* out_target, uint64_t* out_time_ms, char* out_text, uint64_t out_cap);

/* ---- Audio Engine ---- */
int32_t hush_audio_refresh_devices(void);
int32_t hush_audio_device_count(void);
int32_t hush_audio_device_name(int32_t idx, char* out_buf, uint64_t out_cap);
int32_t hush_audio_device_flags(int32_t idx); /* bit0=default, bit1=bluetooth */

/* other_audio_mode: 0=Off, 1=Duck, 2=Mute, 3=Pause */
void    hush_audio_warmup(const char* preferred_name, int32_t avoid_bluetooth);
int32_t hush_audio_start_capture(const char* preferred_name, int32_t avoid_bluetooth, int32_t other_audio_mode);
int32_t hush_audio_stop_capture(void);
int32_t hush_audio_is_capturing(void);
float   hush_audio_get_level(void);
int32_t hush_audio_get_bars(float* out_bars, uint64_t count);
uint64_t hush_audio_get_duration_ms(void);
int32_t hush_audio_get_sample_count(void);
/* Copy captured 16kHz mono float32 samples into internal STT handoff or WAV */
int32_t hush_audio_play_chime(const char* wav_path, float volume);
int32_t hush_audio_load_wav_for_stt(const char* wav_path, uint64_t* out_duration_ms);

/* ---- Transcription Engine (transcribe.cpp v0.6.0) ---- */
#define HUSH_STT_IDLE         0
#define HUSH_STT_LOADING      1
#define HUSH_STT_READY        2
#define HUSH_STT_TRANSCRIBING 3
#define HUSH_STT_DONE         4
#define HUSH_STT_ERROR        5

int32_t hush_stt_init(const char* vad_model_path);
void    hush_stt_shutdown(void);
/* backend_mode: 0=Auto(GPU->CPU), 1=Vulkan, 2=CPU */
int32_t hush_stt_load_model_async(const char* model_path, int32_t backend_mode);
void    hush_stt_unload_model(void);
/* Runs transcription on the most recently captured audio buffer (or loaded WAV).
 * vocab_csv: newline-separated custom terms (may be NULL/empty).
 * style: 0=Default, 1=Verbatim, 2=Clean. */
int32_t hush_stt_start_transcribe(const char* language, const char* vocab_lines, int32_t vad_enabled, int32_t style, int32_t threads);
void    hush_stt_cancel(void);
int32_t hush_stt_poll_state(void);
int32_t hush_stt_get_backend(char* out_buf, uint64_t out_cap);
int32_t hush_stt_get_arch(char* out_buf, uint64_t out_cap);
int32_t hush_stt_is_gpu(void);
int32_t hush_stt_get_result(char* out_text, uint64_t text_cap, char* out_raw, uint64_t raw_cap,
                            char* out_lang, uint64_t lang_cap, char* out_err, uint64_t err_cap,
                            uint64_t* out_latency_ms);
int32_t hush_stt_transcribe_wav_sync(const char* model_path, const char* wav_path, int32_t backend_mode,
                                     const char* language, int32_t style,
                                     char* out_text, uint64_t text_cap, char* out_err, uint64_t err_cap,
                                     uint64_t* out_latency_ms);

/* Internal shared audio buffer access between hush_audio.c and hush_transcribe.c */
const float* hush_audio_borrow_pcm(int32_t* out_count);
void         hush_audio_unlock_pcm(void);
int32_t      hush_audio_copy_pcm_range(int32_t offset, float* out_buf, int32_t max_count);

/* Live streaming / preview STT helpers */
int32_t hush_stt_supports_streaming(void);
int32_t hush_stt_live_start(const char* language, const char* vocab_lines, int32_t style, int32_t allow_offline_preview);
int32_t hush_stt_live_poll_text(char* out_buf, uint64_t out_cap);
/* Returns 1 if native streaming is finalizing (will reach HUSH_STT_DONE), 0 if caller should run normal hush_stt_start_transcribe */
int32_t hush_stt_live_finish(void);
void    hush_stt_live_cancel(void);

/* ---- System / Win32 / Tray / Clipboard / WinHTTP / Secrets ---- */
#define HUSH_TRAY_NONE        0
#define HUSH_TRAY_SHOW        1
#define HUSH_TRAY_DICTATE     2
#define HUSH_TRAY_PASTE_LAST  3
#define HUSH_TRAY_QUIT        4

int32_t  hush_sys_single_instance(void);
void     hush_sys_release_single_instance(void);
uint64_t hush_sys_now_ms(void);
int32_t  hush_sys_appdata_dir(char* out_buf, uint64_t out_cap);
int32_t  hush_sys_exe_dir(char* out_buf, uint64_t out_cap);
int32_t  hush_sys_work_area(int32_t* out_x, int32_t* out_y, int32_t* out_w, int32_t* out_h);
int32_t  hush_sys_foreground_app(char* out_buf, uint64_t out_cap);
int32_t  hush_sys_copy_clipboard(const char* utf8_text);
/* paste_method: 0=CtrlV, 1=CtrlShiftV, 2=ShiftInsert, 3=Direct, 4=ClipboardOnly
 * submit_key: 0=Enter, 1=CtrlEnter, 2=ShiftEnter */
int32_t  hush_sys_deliver_text(const char* utf8_text, int32_t paste_method, int32_t restore_clipboard,
                               int32_t delay_ms, int32_t after_ms, int32_t auto_submit, int32_t submit_key);
int32_t  hush_sys_set_autostart(int32_t enabled, int32_t start_hidden);
int32_t  hush_sys_open_path(const char* utf8_path);
int32_t  hush_sys_delete_file(const char* utf8_path);
int32_t  hush_sys_pick_audio_file(char* out_buf, uint64_t out_cap);
int32_t  hush_sys_scan_gguf_dir(const char* dir_path, char* out_buf, uint64_t out_cap);

int32_t  hush_sys_tray_init(const char* icon_path);
void     hush_sys_tray_set_state(int32_t state, const char* tooltip);
int32_t  hush_sys_tray_poll(void);
void     hush_sys_tray_shutdown(void);

/* Download manager (WinHTTP + BCrypt SHA-256) */
#define HUSH_DL_IDLE      0
#define HUSH_DL_RUNNING   1
#define HUSH_DL_VERIFYING 2
#define HUSH_DL_DONE      3
#define HUSH_DL_ERROR     4
#define HUSH_DL_PAUSED    5

int32_t  hush_sys_download_start(const char* url, const char* dest_path, const char* expected_sha256);
void     hush_sys_download_pause(void);
void     hush_sys_download_cancel(void);
int32_t  hush_sys_download_poll(uint64_t* out_received, uint64_t* out_total, uint64_t* out_bps,
                                char* out_err, uint64_t err_cap);

/* Cloud Cleanup HTTPS POST (WinHTTP, system TLS) */
int32_t  hush_sys_http_post_json(const char* url, const char* auth_header,
                                 const char* extra_hdr_name, const char* extra_hdr_val,
                                 const char* json_body, int32_t timeout_ms,
                                 char* out_body, uint64_t out_cap, int32_t* out_status);

/* Windows Credential Manager */
int32_t  hush_sys_secret_set(const char* name, const char* value);
int32_t  hush_sys_secret_get(const char* name, char* out_buf, uint64_t out_cap);
int32_t  hush_sys_secret_delete(const char* name);

/* Custom Frameless Native Titlebar & Window Controls */
int32_t  hush_win_attach_custom_titlebar(int32_t titlebar_h_px, int32_t controls_w_px, int32_t dark_mode);
void     hush_win_set_dark_frame(int32_t dark_mode);
void     hush_win_minimize(void);
void     hush_win_toggle_maximize(void);
int32_t  hush_win_is_maximized(void);

#ifdef __cplusplus
}
#endif

#endif /* HUSH_NATIVE_H */
