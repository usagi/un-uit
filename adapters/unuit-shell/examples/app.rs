//! Isolated preferences. Pass --tracking for the second model, --fail-once
//! to exercise a rejected write. The backing store lives only for this run.
use std::sync::{
	Mutex,
	atomic::{AtomicBool, Ordering},
};
use unuit_shell::{self as native, Options, app::App};
use unuit_ui::{
	binding::{Schema, Transaction},
	jobs::Context,
	settings::Apply,
	*,
};
use winit::dpi::LogicalSize;

fn flag(s: &str) -> bool {
	std::env::args().any(|v| v == s)
}
fn store<S>(initial: S) -> impl Fn(&Transaction<S, u32>) -> Result<String, String>
where
	S: Clone + PartialEq,
{
	let db = Mutex::new(initial);
	let fail = AtomicBool::new(flag("--fail-once"));
	move |tx| {
		let mut current = db.lock().map_err(|_| "保存先を確認してください")?;
		if *current != *tx.before() {
			return Err("外部変更があります".into());
		}
		if fail.swap(false, Ordering::Relaxed) {
			return Err("保存失敗の試験です。再試行できます".into());
		}
		*current = tx.after().clone();
		Ok(format!("{} 項目をセッションに保存", tx.changes().len()))
	}
}
fn check(ctx: &Context) -> Result<(), String> {
	for i in 1..=5 {
		if ctx.cancelled() {
			return Err("取消".into());
		}
		ctx.report(format!("サンプルを照合中   {} / 5", i));
		std::thread::sleep(std::time::Duration::from_millis(160))
	}
	Ok(())
}
#[derive(Clone, PartialEq)]
struct Placement {
	name: String,
	early: bool,
}
#[derive(Clone, PartialEq)]
struct Library {
	a: Placement,
	b: Placement,
	appearance: Option<u32>,
}
fn library(options: Options<u32>) -> native::Result<()> {
	let m = Library {
		a: Placement {
			name: "Studio".into(),
			early: false,
		},
		b: Placement {
			name: "Lab".into(),
			early: true,
		},
		appearance: Some(41),
	};
	let schema = Schema::default()
		.page(
			101,
			"配置",
			"Studio",
			[
				bind!(Library, a.name, 1, "配置 A   /   表示名"),
				bind!(Library, a.early, 2, "この配置でプレリリースを許可"),
			],
		)
		.page(
			102,
			"配置",
			"Lab",
			[
				bind!(Library, b.name, 3, "配置 B   /   表示名"),
				bind!(Library, b.early, 4, "この配置でプレリリースを許可"),
			],
		)
		.page(
			103,
			"共通",
			"外観",
			[bind!(Library, appearance, 5, "外観").phase(Apply::Live).choices([
				Choice::new(41, "システムに従う"),
				Choice::new(42, "ダーク"),
				Choice::new(43, "ライト"),
			])],
		);
	App::new(m.clone(), schema, Action::new(91, "保存"), Action::new(92, "取消"), store(m))
		.observe(|s| {
			Some(format!(
				"候補の再計算   /   先行版を許可した配置  {} 件",
				u8::from(s.draft().a.early) + u8::from(s.draft().b.early)
			))
		})
		.command(90, "更新候補の照合", |s, ctx| {
			check(&ctx)?;
			let channel = |p: &Placement| if p.early { "先行版" } else { "安定版" };
			let msg = format!("A   {}     /     B   {}", channel(&s.a), channel(&s.b));
			Ok((s, msg))
		})
		.run(options)?;
	Ok(())
}
#[derive(Clone, PartialEq)]
struct Tracking {
	gain: i64,
	up: i64,
	down: i64,
	split: bool,
	right: i64,
	source: Option<u32>,
	port: i64,
	offset: i64,
}
fn tracking(options: Options<u32>) -> native::Result<()> {
	let m = Tracking {
		gain: 100,
		up: 95,
		down: 90,
		split: false,
		right: 100,
		source: Some(41),
		port: 39539,
		offset: 0,
	};
	let running = m.source;
	let percent = Unit::new("%", 1, 0).unwrap();
	let schema = Schema::default()
		.page(
			101,
			"調整",
			"水平",
			[
				bind!(Tracking, gain, 1, "左右の感度")
					.range(0, 200, 1, percent)
					.slider()
					.phase(Apply::Live),
				bind!(Tracking, split, 2, "右の感度を個別に調整"),
				bind!(Tracking, right, 3, "右の感度")
					.range(0, 200, 1, percent)
					.slider()
					.when(2, true),
			],
		)
		.page(
			102,
			"調整",
			"垂直",
			[
				bind!(Tracking, up, 4, "上の感度").range(0, 200, 1, percent).slider(),
				bind!(Tracking, down, 5, "下の感度").range(0, 200, 1, percent).slider(),
				bind!(Tracking, offset, 6, "正面補正")
					.range(-30, 30, 1, Unit::new("°", 1, 0).unwrap())
					.slider(),
			],
		)
		.page(
			103,
			"接続",
			"入力",
			[
				bind!(Tracking, source, 7, "入力方式")
					.choices([Choice::new(41, "カメラ"), Choice::new(42, "ネットワーク")])
					.phase(Apply::Restart),
				bind!(Tracking, port, 8, "受信ポート")
					.range(1, 65535, 1, Unit::new("", 1, 0).unwrap())
					.phase(Apply::Restart),
			],
		);
	App::new(m.clone(), schema, Action::new(91, "保存"), Action::new(92, "取消"), store(m))
		.observe(move |s| {
			Some(if s.draft().source != running {
				"入力方式の反映には再起動が必要です".into()
			} else {
				format!("プレビュー   /   水平 {} %", s.draft().gain)
			})
		})
		.command(90, "正面補正の試算", |mut s, ctx| {
			check(&ctx)?;
			let samples = [-1, -3, -2, -2, -2];
			s.offset = -samples.iter().sum::<i64>() / samples.len() as i64;
			Ok((s, "垂直ページに補正値を反映しました".into()))
		})
		.run(options)?;
	Ok(())
}
fn main() -> native::Result<()> {
	let mut options = Options::new("UNUIT - App", 540);
	options.attributes = options.attributes.with_inner_size(LogicalSize::new(670., 530.));
	if flag("--tracking") { tracking(options) } else { library(options) }
}
