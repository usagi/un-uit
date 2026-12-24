//! Native settings shell. Use binding and jobs directly for an existing loop.
use crate::{Event, Options, Response};
use std::sync::Arc;
use unuit_ui::{
	Action, Outcome, Severity,
	binding::{Bound, Schema, State, Ticket, Transaction},
	jobs::{Context, Job, Update},
	software::Fonts,
	workspace::Tool,
};
type Save<S, K> = Arc<dyn Fn(&Transaction<S, K>) -> std::result::Result<String, String> + Send + Sync>;
type Run<S> = Arc<dyn Fn(S, Context) -> std::result::Result<(S, String), String> + Send + Sync>;
type Observe<S, K> = Box<dyn FnMut(&State<S, K>) -> Option<String>>;
struct Task<S, K> {
	id: K,
	label: &'static str,
	run: Run<S>,
}
enum ResultOf<S, K> {
	Write(Transaction<S, K>, std::result::Result<String, String>),
	Command(std::result::Result<(S, String), String>),
}
struct Active<S, K> {
	job: Job<ResultOf<S, K>>,
	ticket: Option<Ticket>,
	revision: u64,
	id: K,
	cancelled: bool,
}
/// Built-in UI messages. The host can supply text from its own catalog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum AppMessage {
	Wait,
	SaveOrCancel,
	CancelRequested,
	Busy,
	Reverted,
	Commit,
	Settings,
	Unchanged,
	Check,
	Cancel,
	Working,
	Unsaved,
	Cancelled,
	Stale,
	Failed,
	Rejected,
}
impl AppMessage {
	pub fn japanese(self) -> &'static str {
		match self {
			Self::Wait => "処理が完了してから閉じてください",
			Self::SaveOrCancel => "保存または取消を選んでから閉じてください",
			Self::CancelRequested => "取消を要求しました",
			Self::Busy => "処理中です",
			Self::Reverted => "保存時の状態に戻しました",
			Self::Commit => "入力を確定してください",
			Self::Settings => "設定を確認してください",
			Self::Unchanged => "変更はありません",
			Self::Check => "入力を確認してください",
			Self::Cancel => "処理を取り消す",
			Self::Working => "処理中…",
			Self::Unsaved => "追加の変更は未保存です",
			Self::Cancelled => "取り消しました",
			Self::Stale => "変更前の結果を破棄しました",
			Self::Failed => "処理が異常終了しました。保存先を確認してください",
			Self::Rejected => "入力を受け付けられませんでした",
		}
	}
	pub fn english(self) -> &'static str {
		match self {
			Self::Wait => "Wait for the operation to finish before closing.",
			Self::SaveOrCancel => "Save or cancel before closing.",
			Self::CancelRequested => "Cancellation requested.",
			Self::Busy => "An operation is in progress.",
			Self::Reverted => "Restored saved settings.",
			Self::Commit => "Finish editing first.",
			Self::Settings => "Check your settings.",
			Self::Unchanged => "No changes.",
			Self::Check => "Check your input.",
			Self::Cancel => "Cancel operation",
			Self::Working => "Working…",
			Self::Unsaved => "Additional changes are unsaved.",
			Self::Cancelled => "Cancelled.",
			Self::Stale => "Discarded an outdated result.",
			Self::Failed => "Operation failed. Check the destination.",
			Self::Rejected => "Input rejected.",
		}
	}
}
pub struct App<S, K> {
	model: S,
	schema: Schema<S, K>,
	save: Action<K>,
	cancel: Action<K>,
	persist: Save<S, K>,
	tasks: Vec<Task<S, K>>,
	observe: Observe<S, K>,
}
impl<S: Clone + Send + 'static, K: Copy + Eq + Send + std::fmt::Debug + 'static> App<S, K> {
	pub fn new(
		model: S,
		schema: Schema<S, K>,
		save: Action<K>,
		cancel: Action<K>,
		persist: impl Fn(&Transaction<S, K>) -> Result<String, String> + Send + Sync + 'static,
	) -> Self {
		Self {
			model,
			schema,
			save,
			cancel,
			persist: Arc::new(persist),
			tasks: vec![],
			observe: Box::new(|_| None),
		}
	}
	/// Observe draft edits, model updates, reverts and acknowledged saves on the UI thread.
	pub fn observe(mut self, f: impl FnMut(&State<S, K>) -> Option<String> + 'static) -> Self {
		self.observe = Box::new(f);
		self
	}
	/// Commands propose a new draft. Only the originating revision may receive it.
	/// Press the same toolbar action again to request cooperative cancellation.
	pub fn command(
		mut self,
		id: K,
		label: &'static str,
		run: impl Fn(S, Context) -> Result<(S, String), String> + Send + Sync + 'static,
	) -> Self {
		self.tasks.push(Task {
			id,
			label,
			run: Arc::new(run),
		});
		self
	}
	pub fn run(self, options: Options<K>) -> crate::Result<S> {
		self.run_localized(options, Fonts::system()?, |m| m.japanese().into())
	}
	/// Supply Latin-only or custom fonts and resolve messages at event time.
	/// For example, use 'm.english().into()' for an English-only application.
	pub fn run_localized(
		self,
		options: Options<K>,
		mut fonts: Fonts,
		tr: impl Fn(AppMessage) -> std::borrow::Cow<'static, str>,
	) -> crate::Result<S> {
		let Self {
			model,
			schema,
			save,
			cancel,
			persist,
			tasks,
			mut observe,
		} = self;
		let Bound {
			mut state,
			mut root,
			mut workspace,
		} = schema.build(model, save, cancel).map_err(|e| format!("{e:?}"))?;
		let (save, cancel) = state.actions();
		for t in &tasks {
			if [save, cancel].contains(&t.id) || state.studio().panel(t.id).is_some() || state.studio().catalog().get(t.id).is_some() {
				return Err(format!("duplicate command {:?}", t.id).into());
			}
		}
		if !tasks.is_empty() {
			workspace
				.toolbar(
					tasks
						.iter()
						.map(|t| Tool::new(Action::new(t.id, t.label), 176., 1).unwrap().pinned()),
				)
				.map_err(|id| format!("duplicate {id:?}"))?
		}
		let mut workspace = Some(workspace);
		let mut active = None::<Active<S, K>>;
		let mut wake = None;

		crate::run_dialogs(options, &mut root, &mut fonts, |f, h, event| {
			let w = h.workspace_mut();
			match event {
				Event::Ready(proxy) => {
					h.install(workspace.take().unwrap());
					wake = Some(proxy)
				}
				Event::CloseRequested => {
					if active.is_some() {
						f.notice(Severity::Warning, tr(AppMessage::Wait))
					} else if f.composing() || !matches!(state.studio().changes(f,w.unwrap()),Ok(c) if c.is_empty()) {
						f.notice(Severity::Warning, tr(AppMessage::SaveOrCancel))
					} else {
						return Response::Exit(());
					}
				}
				Event::Input(Outcome::Activate(id)) => {
					if let Some(a) = active.as_mut() {
						if a.ticket.is_none() && id == a.id {
							a.cancelled = true;
							a.job.cancel();
							f.notice(Severity::Info, tr(AppMessage::CancelRequested))
						} else {
							f.notice(Severity::Info, tr(AppMessage::Busy))
						}
						return Response::Redraw;
					}
					if id == cancel {
						if state.revert(f, w.unwrap()).is_ok() {
							observe(&state);
							f.notice(Severity::Info, tr(AppMessage::Reverted))
						} else {
							f.notice(Severity::Warning, tr(AppMessage::Commit))
						}
						return Response::Redraw;
					}
					let proxy = wake.clone().unwrap();
					let notify = move || {
						proxy.wake();
					};
					let mut ticket = None;
					let result = if id == save {
						let tx = match state.begin(f, h, None) {
							Ok(tx) => tx,
							Err(e) => {
								f.notice(Severity::Error, format!("{}  {e:?}", tr(AppMessage::Settings)));
								return Response::Redraw;
							}
						};
						if tx.changes().is_empty() {
							state.abort(tx.ticket()).unwrap();
							f.notice(Severity::Info, tr(AppMessage::Unchanged));
							return Response::Redraw;
						}
						ticket = Some(tx.ticket());
						let write = persist.clone();
						Job::spawn(notify, move |_| {
							let result = write(&tx);
							ResultOf::Write(tx, result)
						})
					} else if let Some(t) = tasks.iter().find(|t| t.id == id) {
						let Ok(snapshot) = state.begin(f, h, None) else {
							f.notice(Severity::Warning, tr(AppMessage::Check));
							return Response::Redraw;
						};
						state.abort(snapshot.ticket()).unwrap();
						let s = state.draft().clone();
						let run = t.run.clone();
						Job::spawn(notify, move |ctx| ResultOf::Command(run(s, ctx)))
					} else {
						return Response::Keep;
					};
					match result {
						Ok(job) => {
							let w = h.workspace_mut().unwrap();
							for t in &tasks {
								w.set_tool_enabled(t.id, t.id == id);
								if t.id == id {
									w.set_tool_label(id, tr(AppMessage::Cancel));
								}
							}
							active = Some(Active {
								job,
								ticket,
								revision: state.revision(),
								id,
								cancelled: false,
							});
							f.notice(Severity::Info, tr(AppMessage::Working))
						}
						Err(e) => {
							if let Some(t) = ticket {
								state.abort(t).unwrap()
							}
							f.notice(Severity::Error, e.to_string())
						}
					}
				}
				Event::Input(out) => {
					if state.input(f, out).is_none() {
						return Response::Keep;
					}
					if let Some(msg) = observe(&state) {
						f.notice(Severity::Info, msg)
					} else {
						f.clear_notice()
					}
				}
				Event::Refresh => {
					let Some(update) = active.as_mut().and_then(|a| a.job.poll()) else {
						return Response::Keep;
					};
					if let Update::Progress(s) = update {
						if !active.as_ref().unwrap().cancelled {
							f.notice(Severity::Info, s)
						}
						return Response::Redraw;
					}
					let a = active.take().unwrap();
					let w = w.unwrap();
					for t in &tasks {
						w.set_tool_label(t.id, t.label);
						w.set_tool_enabled(t.id, true);
					}
					match update {
						Update::Done(ResultOf::Write(tx, Ok(msg))) => {
							state.commit(tx).unwrap();
							observe(&state);
							f.notice(
								Severity::Success,
								if a.revision == state.revision() {
									msg
								} else {
									format!("{msg}  {}", tr(AppMessage::Unsaved))
								},
							)
						}
						Update::Done(ResultOf::Command(_)) if a.cancelled => f.notice(Severity::Info, tr(AppMessage::Cancelled)),
						Update::Done(ResultOf::Command(_)) if a.revision != state.revision() => {
							f.notice(Severity::Warning, tr(AppMessage::Stale))
						}
						Update::Done(ResultOf::Command(Ok((s, msg)))) => match state.update(f, w, |d| *d = s) {
							Ok(()) => {
								observe(&state);
								f.notice(Severity::Success, msg)
							}
							Err(e) => f.notice(Severity::Error, format!("{e:?}")),
						},
						other => {
							if let Some(ticket) = a.ticket {
								state.abort(ticket).unwrap()
							}
							let msg = match other {
								Update::Done(ResultOf::Command(Err(e)) | ResultOf::Write(_, Err(e))) => e,
								_ => tr(AppMessage::Failed).into_owned(),
							};
							f.notice(Severity::Error, msg)
						}
					}
				}
				Event::Rejected(_) => f.notice(Severity::Error, tr(AppMessage::Rejected)),
				_ => return Response::Keep,
			}
			Response::Redraw
		})?;
		Ok(state.saved().clone())
	}
}
