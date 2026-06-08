use arboard::Clipboard;
use reqwest::blocking::Client;
use reqwest::header::{HeaderMap, HeaderValue, REFERER};
use rodio::{Decoder, OutputStream, Sink};
use std::io::{BufReader, Cursor, Write};
use std::process;
use std::process::{Child, Command, Stdio};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::thread;
use std::time::Duration;

const POLL_INTERVAL_MS: u64 = 350;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Engine {
    System,
    Baidu,
}

#[derive(Clone, Debug)]
struct Config {
    language: Option<String>,
    engine: Engine,
    baidu_voice: String,
    single_line_only: bool,
}

enum Playback {
    Process(Child),
    BaiduAudio {
        _stream: OutputStream,
        sink: Sink,
    },
}

struct Speaker {
    playback: Option<Playback>,
    config: Config,
    http_client: Client,
}

fn main() {
    let config = match parse_args() {
        Ok(config) => config,
        Err(err) => {
            eprintln!("参数错误: {err}");
            print_help();
            return;
        }
    };

    let running = Arc::new(AtomicBool::new(true));
    let running_for_handler = Arc::clone(&running);

    if let Err(err) = ctrlc::set_handler(move || {
        running_for_handler.store(false, Ordering::SeqCst);
    }) {
        eprintln!("注册 Ctrl+C 处理器失败: {err}");
    }

    let mut clipboard = match Clipboard::new() {
        Ok(clipboard) => clipboard,
        Err(err) => {
            eprintln!("初始化剪贴板失败: {err}");
            return;
        }
    };

    println!(
        "copy-voice 已启动：引擎={:?}，{}，按 Ctrl+C 退出。",
        config.engine,
        if config.single_line_only {
            "仅朗读非空单行"
        } else {
            "朗读非空文本"
        }
    );

    let http_client = match Client::builder().timeout(Duration::from_secs(12)).build() {
        Ok(client) => client,
        Err(err) => {
            eprintln!("初始化 HTTP 客户端失败: {err}");
            return;
        }
    };

    let mut speaker = Speaker {
        playback: None,
        config,
        http_client,
    };

    let mut last_clipboard_text = String::new();

    while running.load(Ordering::SeqCst) {
        speaker.cleanup_finished();

        if let Ok(current_text) = clipboard.get_text() {
            let normalized = normalize_text(&current_text);

            // 只要剪贴板内容变化，就先停止当前播放，确保可被打断。
            if normalized != last_clipboard_text {
                speaker.stop_current();
                last_clipboard_text = normalized.clone();

                if should_speak(&normalized, speaker.config.single_line_only) {
                    match speaker.speak(&normalized) {
                        Ok(()) => println!("朗读: {}", preview(&normalized, 40)),
                        Err(err) => eprintln!("朗读失败: {err}"),
                    }
                }
            }
        }

        thread::sleep(Duration::from_millis(POLL_INTERVAL_MS));
    }

    speaker.stop_current();
    println!("copy-voice 已退出。");
}

fn parse_args() -> Result<Config, String> {
    let mut config = Config {
        language: None,
        engine: Engine::System,
        baidu_voice: String::from("normal"),
        single_line_only: false,
    };

    let mut args = std::env::args().skip(1);

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--lang" | "-l" => {
                let value = args
                    .next()
                    .ok_or_else(|| String::from("--lang/-l 需要一个语言值，例如 ja-JP"))?;
                config.language = Some(value);
            }
            "--engine" => {
                let value = args
                    .next()
                    .ok_or_else(|| String::from("--engine 需要 system 或 baidu"))?;
                config.engine = parse_engine(&value)?;
            }
            "--baidu-voice" => {
                let value = args
                    .next()
                    .ok_or_else(|| String::from("--baidu-voice 需要音色值，例如 normal"))?;
                config.baidu_voice = parse_baidu_voice(&value)?;
            }
            "--single-line-only" => {
                config.single_line_only = true;
            }
            "--help" | "-h" => {
                print_help();
                process::exit(0);
            }
            _ => {
                return Err(format!("不支持的参数: {arg}"));
            }
        }
    }

    Ok(config)
}

fn parse_engine(value: &str) -> Result<Engine, String> {
    match value.to_ascii_lowercase().as_str() {
        "system" => Ok(Engine::System),
        "baidu" => Ok(Engine::Baidu),
        _ => Err(format!("不支持的引擎: {value}（可选: system, baidu）")),
    }
}

fn parse_baidu_voice(value: &str) -> Result<String, String> {
    match value.to_ascii_lowercase().as_str() {
        "soft" | "normal" | "bright" => Ok(value.to_ascii_lowercase()),
        _ => Err(format!(
            "不支持的百度音色: {value}（可选: soft, normal, bright）"
        )),
    }
}

fn print_help() {
    println!(
        "copy-voice 用法:\n\n  copy-voice [选项]\n\n选项:\n  -l, --lang <语言代码>         指定语言，如 ja-JP\n      --engine <system|baidu>   选择朗读引擎，默认 system\n      --baidu-voice <音色>       百度音色: soft|normal|bright\n      --single-line-only         仅朗读非空单行\n  -h, --help                    查看帮助\n\n示例:\n  copy-voice --lang ja-JP --single-line-only\n  copy-voice --engine baidu --lang ja-JP --baidu-voice bright\n"
    );
}

fn normalize_text(text: &str) -> String {
    text.trim().replace("\r\n", "\n")
}

fn should_speak(text: &str, single_line_only: bool) -> bool {
    if text.is_empty() {
        return false;
    }

    if single_line_only {
        return !text.contains('\n') && !text.contains('\r');
    }

    true
}

fn preview(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }

    text.chars().take(max_chars).collect::<String>() + "..."
}

impl Speaker {
    fn speak(&mut self, text: &str) -> Result<(), String> {
        self.playback = match self.config.engine {
            Engine::System => Some(start_system_tts(text, self.config.language.as_deref())?),
            Engine::Baidu => Some(start_baidu_tts(
                &self.http_client,
                text,
                self.config.language.as_deref(),
                &self.config.baidu_voice,
            )?),
        };

        Ok(())
    }

    fn stop_current(&mut self) {
        if let Some(playback) = self.playback.take() {
            match playback {
                Playback::Process(mut child) => {
                    let _ = child.kill();
                    let _ = child.wait();
                }
                Playback::BaiduAudio { sink, .. } => {
                    sink.stop();
                }
            }
        }
    }

    fn cleanup_finished(&mut self) {
        if let Some(Playback::Process(child)) = self.playback.as_mut() {
            match child.try_wait() {
                Ok(Some(_)) => {
                    self.playback = None;
                }
                Ok(None) => {}
                Err(_) => {
                    self.playback = None;
                }
            }
        }

        if let Some(Playback::BaiduAudio { sink, .. }) = self.playback.as_ref() {
            if sink.empty() {
                self.playback = None;
            }
        }
    }
}

fn start_baidu_tts(
    client: &Client,
    text: &str,
    language: Option<&str>,
    baidu_voice: &str,
) -> Result<Playback, String> {
    let lan = to_baidu_lang(language);
    let spd = baidu_voice_to_spd(baidu_voice);

    let encoded_text = urlencoding::encode(text);
    let query_lang = format!("{}2zh", lan);
    let url = format!(
        "https://fanyi.baidu.com/gettts?lan={lan}&text={encoded_text}&spd={spd}&source=web"
    );

    let referer_value = format!(
        "https://fanyi.baidu.com/mtpe-individual/transText?query={encoded_text}&lang={query_lang}"
    );

    let mut headers = HeaderMap::new();
    let referer = HeaderValue::from_str(&referer_value)
        .map_err(|err| format!("构造 Referer 失败: {err}"))?;
    headers.insert(REFERER, referer);

    let response = client
        .get(url)
        .headers(headers)
        .send()
        .map_err(|err| format!("请求百度 TTS 失败: {err}"))?;

    if !response.status().is_success() {
        return Err(format!("百度 TTS 返回异常状态: {}", response.status()));
    }

    let bytes = response
        .bytes()
        .map_err(|err| format!("读取百度音频失败: {err}"))?;

    let (_stream, stream_handle) =
        OutputStream::try_default().map_err(|err| format!("初始化音频输出失败: {err}"))?;
    let sink = Sink::try_new(&stream_handle).map_err(|err| format!("创建音频播放器失败: {err}"))?;

    let cursor = Cursor::new(bytes.to_vec());
    let source = Decoder::new(BufReader::new(cursor))
        .map_err(|err| format!("解码百度音频失败: {err}"))?;

    sink.append(source);
    sink.play();

    Ok(Playback::BaiduAudio { sink, _stream })
}

fn baidu_voice_to_spd(voice: &str) -> u8 {
    match voice {
        "soft" => 2,
        "normal" => 5,
        "bright" => 8,
        _ => 5,
    }
}

fn to_baidu_lang(language: Option<&str>) -> &'static str {
    match language
        .unwrap_or("ja-JP")
        .to_ascii_lowercase()
        .as_str()
    {
        "ja" | "ja-jp" => "jp",
        "zh" | "zh-cn" | "zh-hans" => "zh",
        "en" | "en-us" | "en-gb" => "en",
        _ => "jp",
    }
}

fn run_with_stdin(program: &str, args: &[String], text: &str) -> Result<Child, String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|err| format!("无法启动命令 `{program}`: {err}"))?;

    if let Some(stdin) = child.stdin.as_mut() {
        stdin
            .write_all(text.as_bytes())
            .map_err(|err| format!("向 `{program}` 写入文本失败: {err}"))?;
    }

    Ok(child)
}

fn start_system_tts(text: &str, language: Option<&str>) -> Result<Playback, String> {
    #[cfg(target_os = "macos")]
    {
        let mut args = Vec::new();
        if let Some(lang) = language {
            args.push(String::from("-v"));
            args.push(macos_voice_from_language(lang));
        }
        args.push(String::from("-f"));
        args.push(String::from("-"));
        return run_with_stdin("say", &args, text).map(Playback::Process);
    }

    #[cfg(target_os = "windows")]
    {
        let escaped_lang = language.unwrap_or("").replace('\'', "''");
        let script = format!(
            "Add-Type -AssemblyName System.Speech; \
$s = New-Object System.Speech.Synthesis.SpeechSynthesizer; \
$lang = '{escaped_lang}'; \
if ($lang -ne '') {{ try {{ $ci = [System.Globalization.CultureInfo]::GetCultureInfo($lang); $s.SelectVoiceByHints([System.Speech.Synthesis.VoiceGender]::NotSet, [System.Speech.Synthesis.VoiceAge]::NotSet, 0, $ci) }} catch {{}} }}; \
$s.Speak([Console]::In.ReadToEnd())"
        );
        let args = vec![
            String::from("-NoProfile"),
            String::from("-Command"),
            script,
        ];
        return run_with_stdin("powershell", &args, text).map(Playback::Process);
    }

    #[cfg(target_os = "linux")]
    {
        let candidates: [(&str, &[&str]); 4] = [
            ("spd-say", &["-w"]),
            ("espeak-ng", &[]),
            ("espeak", &[]),
            ("festival", &["--tts"]),
        ];

        let mut last_error = String::from("未找到可用语音引擎");

        for (program, base_args) in candidates {
            let mut args: Vec<String> = base_args.iter().map(|arg| (*arg).to_string()).collect();
            if let Some(lang) = language {
                match program {
                    "spd-say" => {
                        args.push(String::from("-l"));
                        args.push(lang.to_string());
                    }
                    "espeak-ng" | "espeak" => {
                        args.push(String::from("-v"));
                        args.push(lang.to_string());
                    }
                    _ => {}
                }
            }

            match run_with_stdin(program, &args, text) {
                Ok(child) => return Ok(Playback::Process(child)),
                Err(err) => last_error = err,
            }
        }

        return Err(last_error);
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        let _ = (text, language);
        Err(String::from("当前系统暂不支持自动朗读"))
    }
}

#[cfg(target_os = "macos")]
fn macos_voice_from_language(language: &str) -> String {
    match language.to_ascii_lowercase().as_str() {
        "zh" | "zh-cn" | "zh-hans" => String::from("Tingting"),
        "zh-tw" | "zh-hant" => String::from("Meijia"),
        "ja" | "ja-jp" => String::from("Kyoko"),
        _ => language.to_string(),
    }
}
