use arboard::Clipboard;
use auto_launch::{AutoLaunch, AutoLaunchBuilder};
use reqwest::blocking::Client;
use reqwest::header::{HeaderMap, HeaderValue, REFERER};
use rodio::{Decoder, OutputStream, Sink};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{BufReader, Cursor, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{
	atomic::{AtomicBool, AtomicU64, Ordering},
	Arc, Mutex,
};
use std::thread;
use std::time::Duration;
use tray_icon::menu::{
	CheckMenuItem, IsMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu,
};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder, TrayIconEvent};
use winit::application::ApplicationHandler;
use winit::event::StartCause;
use winit::event_loop::{ActiveEventLoop, EventLoop};

const POLL_INTERVAL_MS: u64 = 350;
const OPEN_URL: &str = "https://copy-voice.magiconch.com/?from=shell";
const CONFIG_FILE_NAME: &str = "copy-voice.config.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Engine {
	System,
	Baidu,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Language {
	Chinese,
	English,
	Japanese,
	Cantonese,
}

#[derive(Clone, Copy, Debug)]
struct Settings {
	language: Language,
	engine: Engine,
	single_line_only: bool,
	auto_start: bool,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
struct PersistedSettings {
	language: Language,
	engine: Engine,
	single_line_only: bool,
}

#[derive(Clone)]
struct Shared {
	settings: Arc<Mutex<Settings>>,
	running: Arc<AtomicBool>,
	restart_tick: Arc<AtomicU64>,
	auto_launch: Arc<Mutex<Option<AutoLaunch>>>,
}

struct MenuRefs {
	open_item: MenuItem,
	lang_zh: CheckMenuItem,
	lang_en: CheckMenuItem,
	lang_ja: CheckMenuItem,
	lang_yue: CheckMenuItem,
	single_line_item: CheckMenuItem,
	auto_start_item: CheckMenuItem,
	engine_system: CheckMenuItem,
	engine_baidu: CheckMenuItem,
	restart_item: MenuItem,
	quit_item: MenuItem,
}

#[derive(Debug)]
enum UserEvent {
	Tray(TrayIconEvent),
	Menu(tray_icon::menu::MenuEvent),
}

struct TrayApp {
	shared: Shared,
	tray_icon: Option<TrayIcon>,
	menu_refs: Option<MenuRefs>,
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
	http_client: Client,
}

fn main() {
	let mut auto_builder = AutoLaunchBuilder::new();
	let auto_launch = std::env::current_exe().ok().and_then(|exe| {
		auto_builder
			.set_app_name("copy-voice")
			.set_app_path(exe.to_string_lossy().as_ref())
			.set_use_launch_agent(true)
			.build()
			.ok()
	});

	let auto_enabled = auto_launch
		.as_ref()
		.and_then(|x| x.is_enabled().ok())
		.unwrap_or(false);

	let loaded = load_settings_from_file();
	let shared = Shared {
		settings: Arc::new(Mutex::new(Settings {
			language: loaded.language,
			engine: loaded.engine,
			single_line_only: loaded.single_line_only,
			auto_start: auto_enabled,
		})),
		running: Arc::new(AtomicBool::new(true)),
		restart_tick: Arc::new(AtomicU64::new(0)),
		auto_launch: Arc::new(Mutex::new(auto_launch)),
	};

	start_service_thread(shared.clone());

	if let Err(err) = run_tray(shared.clone()) {
		eprintln!("托盘初始化失败: {err}");
	}
}

fn run_tray(shared: Shared) -> Result<(), String> {
	let event_loop = EventLoop::<UserEvent>::with_user_event()
		.build()
		.map_err(|e| e.to_string())?;

	let proxy = event_loop.create_proxy();
	TrayIconEvent::set_event_handler(Some(move |event| {
		let _ = proxy.send_event(UserEvent::Tray(event));
	}));

	let proxy = event_loop.create_proxy();
	MenuEvent::set_event_handler(Some(move |event| {
		let _ = proxy.send_event(UserEvent::Menu(event));
	}));

	let mut app = TrayApp {
		shared,
		tray_icon: None,
		menu_refs: None,
	};

	event_loop.run_app(&mut app).map_err(|e| e.to_string())
}

impl ApplicationHandler<UserEvent> for TrayApp {
	fn resumed(&mut self, _event_loop: &ActiveEventLoop) {}

	fn new_events(&mut self, event_loop: &ActiveEventLoop, cause: StartCause) {
		if cause != StartCause::Init {
			return;
		}

		let (tray_menu, refs) = match build_menu(&self.shared) {
			Ok(v) => v,
			Err(err) => {
				eprintln!("构建菜单失败: {err}");
				event_loop.exit();
				return;
			}
		};

		let icon = match build_temp_icon() {
			Ok(v) => v,
			Err(err) => {
				eprintln!("构建图标失败: {err}");
				event_loop.exit();
				return;
			}
		};

		let mut tray_builder = TrayIconBuilder::new()
			.with_menu(Box::new(tray_menu.clone()))
			.with_tooltip("copy-voice")
			.with_icon(icon)
			.with_title("copy-voice");

		#[cfg(target_os = "macos")]
		{
			tray_builder = tray_builder.with_icon_as_template(true);
		}

		match tray_builder.build() {
			Ok(tray_icon) => {
				self.tray_icon = Some(tray_icon);
				self.menu_refs = Some(refs);
				print_snapshot("托盘启动", &self.shared);
			}
			Err(err) => {
				eprintln!("托盘初始化失败: {err}");
				event_loop.exit();
				return;
			}
		}

		#[cfg(target_os = "macos")]
		{
			use objc2_core_foundation::CFRunLoop;

			let rl = CFRunLoop::main().expect("主线程 runloop 不可用");
			rl.wake_up();
		}
	}

	fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
		match event {
			UserEvent::Menu(menu_event) => {
				if let Some(refs) = &self.menu_refs {
					handle_menu_event(&self.shared, refs, menu_event.id);
				}
			}
			UserEvent::Tray(_tray_event) => {}
		}

		if !self.shared.running.load(Ordering::SeqCst) {
			event_loop.exit();
		}
	}

	fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
		if !self.shared.running.load(Ordering::SeqCst) {
			event_loop.exit();
		}
	}

	fn window_event(
		&mut self,
		_event_loop: &ActiveEventLoop,
		_window_id: winit::window::WindowId,
		_event: winit::event::WindowEvent,
	) {
	}
}

fn build_menu(shared: &Shared) -> Result<(Menu, MenuRefs), String> {
	let settings = *shared.settings.lock().map_err(|_| "读取设置失败".to_string())?;

	let menu = Menu::new();

	let open_item = MenuItem::new("复制朗读（打开 https://copy-voice.magiconch.com/?from=shell ）", true, None);
	let sep1 = PredefinedMenuItem::separator();

	let lang_zh = CheckMenuItem::new("中文", true, settings.language == Language::Chinese, None);
	let lang_en = CheckMenuItem::new("英文", true, settings.language == Language::English, None);
	let lang_ja = CheckMenuItem::new("日语", true, settings.language == Language::Japanese, None);
	let lang_yue = CheckMenuItem::new("粤语", true, settings.language == Language::Cantonese, None);
	let language_sub = Submenu::with_items(
		"语言选择",
		true,
		&[
			&lang_zh as &dyn IsMenuItem,
			&lang_en as &dyn IsMenuItem,
			&lang_ja as &dyn IsMenuItem,
			&lang_yue as &dyn IsMenuItem,
		],
	)
	.map_err(|e| e.to_string())?;

	let single_line_item = CheckMenuItem::new("仅朗读单行", true, settings.single_line_only, None);
	let auto_start_item = CheckMenuItem::new("开机启动", true, settings.auto_start, None);
	let options_sub = Submenu::with_items(
		"选项",
		true,
		&[
			&single_line_item as &dyn IsMenuItem,
			&auto_start_item as &dyn IsMenuItem,
		],
	)
	.map_err(|e| e.to_string())?;

	let engine_system = CheckMenuItem::new("系统", true, settings.engine == Engine::System, None);
	let engine_baidu = CheckMenuItem::new("百度翻译", true, settings.engine == Engine::Baidu, None);
	let engine_sub = Submenu::with_items(
		"朗读引擎",
		true,
		&[
			&engine_system as &dyn IsMenuItem,
			&engine_baidu as &dyn IsMenuItem,
		],
	)
	.map_err(|e| e.to_string())?;

	let sep2 = PredefinedMenuItem::separator();
	let restart_item = MenuItem::new("重启服务", true, None);
	let sep3 = PredefinedMenuItem::separator();
	let quit_item = MenuItem::new("退出", true, None);

	menu
		.append_items(&[
			&open_item as &dyn IsMenuItem,
			&sep1 as &dyn IsMenuItem,
			&language_sub as &dyn IsMenuItem,
			&options_sub as &dyn IsMenuItem,
			&engine_sub as &dyn IsMenuItem,
			&sep2 as &dyn IsMenuItem,
			&restart_item as &dyn IsMenuItem,
			&sep3 as &dyn IsMenuItem,
			&quit_item as &dyn IsMenuItem,
		])
		.map_err(|e| e.to_string())?;

	Ok((
		menu,
		MenuRefs {
			open_item,
			lang_zh,
			lang_en,
			lang_ja,
			lang_yue,
			single_line_item,
			auto_start_item,
			engine_system,
			engine_baidu,
			restart_item,
			quit_item,
		},
	))
}

fn handle_menu_event(shared: &Shared, refs: &MenuRefs, event_id: tray_icon::menu::MenuId) {
	if event_id == *refs.open_item.id() {
		if let Err(err) = open::that(OPEN_URL) {
			eprintln!("打开网页失败: {err}");
		}
		return;
	}

	if event_id == *refs.lang_zh.id() {
		set_language(shared, refs, Language::Chinese);
		return;
	}
	if event_id == *refs.lang_en.id() {
		set_language(shared, refs, Language::English);
		return;
	}
	if event_id == *refs.lang_ja.id() {
		set_language(shared, refs, Language::Japanese);
		return;
	}
	if event_id == *refs.lang_yue.id() {
		set_language(shared, refs, Language::Cantonese);
		return;
	}

	if event_id == *refs.engine_system.id() {
		set_engine(shared, refs, Engine::System);
		return;
	}
	if event_id == *refs.engine_baidu.id() {
		set_engine(shared, refs, Engine::Baidu);
		return;
	}

	if event_id == *refs.single_line_item.id() {
		if let Ok(mut settings) = shared.settings.lock() {
			settings.single_line_only = !settings.single_line_only;
			refs.single_line_item.set_checked(settings.single_line_only);
			save_settings_to_file(*settings);
		}
		print_snapshot("切换仅单行", shared);
		return;
	}

	if event_id == *refs.auto_start_item.id() {
		toggle_auto_start(shared, refs);
		return;
	}

	if event_id == *refs.restart_item.id() {
		shared.restart_tick.fetch_add(1, Ordering::SeqCst);
		print_snapshot("重启服务", shared);
		return;
	}

	if event_id == *refs.quit_item.id() {
		shared.running.store(false, Ordering::SeqCst);
	}
}

fn set_language(shared: &Shared, refs: &MenuRefs, language: Language) {
	if let Ok(mut settings) = shared.settings.lock() {
		settings.language = language;
		refs.lang_zh.set_checked(language == Language::Chinese);
		refs.lang_en.set_checked(language == Language::English);
		refs.lang_ja.set_checked(language == Language::Japanese);
		refs.lang_yue.set_checked(language == Language::Cantonese);
		save_settings_to_file(*settings);
	}
	print_snapshot("切换语言", shared);
}

fn set_engine(shared: &Shared, refs: &MenuRefs, engine: Engine) {
	if let Ok(mut settings) = shared.settings.lock() {
		settings.engine = engine;
		refs.engine_system.set_checked(engine == Engine::System);
		refs.engine_baidu.set_checked(engine == Engine::Baidu);
		save_settings_to_file(*settings);
	}
	print_snapshot("切换引擎", shared);
}

fn toggle_auto_start(shared: &Shared, refs: &MenuRefs) {
	let enable_now = if let Ok(mut settings) = shared.settings.lock() {
		settings.auto_start = !settings.auto_start;
		settings.auto_start
	} else {
		false
	};

	let mut final_value = enable_now;
	if let Ok(guard) = shared.auto_launch.lock() {
		if let Some(auto) = guard.as_ref() {
			let result = if enable_now { auto.enable() } else { auto.disable() };
			if let Err(err) = result {
				eprintln!("切换开机启动失败: {err}");
				final_value = !enable_now;
			}
		}
	}

	if let Ok(mut settings) = shared.settings.lock() {
		settings.auto_start = final_value;
		refs.auto_start_item.set_checked(final_value);
	}

	print_snapshot("切换开机启动", shared);
}

fn print_snapshot(action: &str, shared: &Shared) {
	if let Ok(settings) = shared.settings.lock() {
		println!(
			"[{action}] 语言={}, 引擎={}, 仅单行={}, 开机启动={}",
			language_label(settings.language),
			engine_label(settings.engine),
			settings.single_line_only,
			settings.auto_start
		);
	}
}

fn settings_file_path() -> PathBuf {
	let base_dir = std::env::current_exe()
		.ok()
		.and_then(|p| p.parent().map(|x| x.to_path_buf()))
		.or_else(|| std::env::current_dir().ok())
		.unwrap_or_else(|| PathBuf::from("."));

	base_dir.join(CONFIG_FILE_NAME)
}

fn load_settings_from_file() -> PersistedSettings {
	let default_value = PersistedSettings {
		language: Language::Japanese,
		engine: Engine::System,
		single_line_only: false,
	};

	let path = settings_file_path();
	let content = match fs::read_to_string(&path) {
		Ok(s) => s,
		Err(_) => return default_value,
	};

	match serde_json::from_str::<PersistedSettings>(&content) {
		Ok(v) => v,
		Err(err) => {
			eprintln!("读取配置文件失败，使用默认配置: {err}");
			default_value
		}
	}
}

fn save_settings_to_file(settings: Settings) {
	let persisted = PersistedSettings {
		language: settings.language,
		engine: settings.engine,
		single_line_only: settings.single_line_only,
	};

	let path = settings_file_path();
	let json = match serde_json::to_string_pretty(&persisted) {
		Ok(v) => v,
		Err(err) => {
			eprintln!("序列化配置失败: {err}");
			return;
		}
	};

	if let Err(err) = fs::write(path, json) {
		eprintln!("保存配置文件失败: {err}");
	}
}

fn build_temp_icon() -> Result<Icon, String> {
	let w = 16;
	let h = 16;
	let mut rgba = vec![0u8; w * h * 4];

	for y in 0..h {
		for x in 0..w {
			let idx = (y * w + x) * 4;

			// 临时图标：简化音量波纹，保证在菜单栏有足够对比度。
			let speaker_body = (x >= 2 && x <= 4) && (y >= 5 && y <= 10);
			let wave_1 = (x == 7 && y >= 6 && y <= 9) || (x == 8 && (y == 5 || y == 10));
			let wave_2 = (x == 10 && y >= 4 && y <= 11) || (x == 11 && (y == 3 || y == 12));

			if speaker_body || wave_1 || wave_2 {
				rgba[idx] = 0;
				rgba[idx + 1] = 0;
				rgba[idx + 2] = 0;
				rgba[idx + 3] = 255;
			} else {
				rgba[idx] = 0;
				rgba[idx + 1] = 0;
				rgba[idx + 2] = 0;
				rgba[idx + 3] = 0;
			}
		}
	}

	Icon::from_rgba(rgba, w as u32, h as u32).map_err(|e| e.to_string())
}

fn start_service_thread(shared: Shared) {
	thread::spawn(move || {
		let mut clipboard = match Clipboard::new() {
			Ok(c) => c,
			Err(err) => {
				eprintln!("初始化剪贴板失败: {err}");
				return;
			}
		};

		let http_client = match Client::builder().timeout(Duration::from_secs(12)).build() {
			Ok(c) => c,
			Err(err) => {
				eprintln!("初始化 HTTP 客户端失败: {err}");
				return;
			}
		};

		let mut speaker = Speaker {
			playback: None,
			http_client,
		};
		let mut last_text = String::new();
		let mut local_restart = shared.restart_tick.load(Ordering::SeqCst);

		while shared.running.load(Ordering::SeqCst) {
			speaker.cleanup_finished();

			let current_restart = shared.restart_tick.load(Ordering::SeqCst);
			if current_restart != local_restart {
				local_restart = current_restart;
				last_text.clear();
				speaker.stop_current();
			}

			if let Ok(raw_text) = clipboard.get_text() {
				let text = normalize_text(&raw_text);
				if text != last_text {
					speaker.stop_current();
					last_text = text.clone();

					if let Ok(settings) = shared.settings.lock() {
						if should_speak(&text, settings.single_line_only) {
							let _ = speaker.speak(&text, *settings);
						}
					}
				}
			}

			thread::sleep(Duration::from_millis(POLL_INTERVAL_MS));
		}

		speaker.stop_current();
	});
}

impl Speaker {
	fn speak(&mut self, text: &str, settings: Settings) -> Result<(), String> {
		self.playback = match settings.engine {
			Engine::System => Some(start_system_tts(text, settings.language)?),
			Engine::Baidu => Some(start_baidu_tts(&self.http_client, text, settings.language)?),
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
				Ok(Some(_)) => self.playback = None,
				Ok(None) => {}
				Err(_) => self.playback = None,
			}
		}

		if let Some(Playback::BaiduAudio { sink, .. }) = self.playback.as_ref() {
			if sink.empty() {
				self.playback = None;
			}
		}
	}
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

fn language_label(language: Language) -> &'static str {
	match language {
		Language::Chinese => "中文",
		Language::English => "英文",
		Language::Japanese => "日语",
		Language::Cantonese => "粤语",
	}
}

fn engine_label(engine: Engine) -> &'static str {
	match engine {
		Engine::System => "系统",
		Engine::Baidu => "百度翻译",
	}
}

fn language_code(language: Language) -> &'static str {
	match language {
		Language::Chinese => "zh-CN",
		Language::English => "en-US",
		Language::Japanese => "ja-JP",
		Language::Cantonese => "yue-HK",
	}
}

fn start_baidu_tts(client: &Client, text: &str, language: Language) -> Result<Playback, String> {
	let lan = baidu_lang(language);
	let spd = 5;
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

	Ok(Playback::BaiduAudio {
		_stream,
		sink,
	})
}

fn baidu_lang(language: Language) -> &'static str {
	match language {
		Language::Chinese => "zh",
		Language::English => "en",
		Language::Japanese => "jp",
		Language::Cantonese => "cte",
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

fn start_system_tts(text: &str, language: Language) -> Result<Playback, String> {
	let lang = language_code(language);

	#[cfg(target_os = "macos")]
	{
		let mut args = Vec::new();
		args.push(String::from("-v"));
		args.push(macos_voice_from_language(lang));
		args.push(String::from("-f"));
		args.push(String::from("-"));
		return run_with_stdin("say", &args, text).map(Playback::Process);
	}

	#[cfg(target_os = "windows")]
	{
		let escaped_lang = lang.replace('\'', "''");
		let script = format!(
			"Add-Type -AssemblyName System.Speech; \
+$s = New-Object System.Speech.Synthesis.SpeechSynthesizer; \
+$ci = [System.Globalization.CultureInfo]::GetCultureInfo('{escaped_lang}'); \
+$s.SelectVoiceByHints([System.Speech.Synthesis.VoiceGender]::NotSet, [System.Speech.Synthesis.VoiceAge]::NotSet, 0, $ci); \
+$s.Speak([Console]::In.ReadToEnd())"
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
			let mut args: Vec<String> = base_args.iter().map(|x| (*x).to_string()).collect();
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
			match run_with_stdin(program, &args, text) {
				Ok(child) => return Ok(Playback::Process(child)),
				Err(err) => last_error = err,
			}
		}
		return Err(last_error);
	}

	#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
	{
		let _ = (text, lang);
		Err(String::from("当前系统暂不支持自动朗读"))
	}
}

#[cfg(target_os = "macos")]
fn macos_voice_from_language(language: &str) -> String {
	match language.to_ascii_lowercase().as_str() {
		"zh-cn" => String::from("Tingting"),
		"en-us" => String::from("Samantha"),
		"ja-jp" => String::from("Kyoko"),
		"yue-hk" => String::from("Sinji"),
		_ => language.to_string(),
	}
}
