//! Dedicated stdio for a host-launched designer. Coalesce edits while waiting for acknowledgement.
use super::*;
use std::{
	io::{Read, Write},
	sync::mpsc::{SyncSender, sync_channel},
	thread,
};
pub(super) struct Link {
	send: SyncSender<String>,
	sent: Option<Id>,
	waiting: bool,
}
pub(super) fn channel(reply: ReplyTo<Id, Edit>) -> SyncSender<String> {
	pipe(move |e| reply.post(e))
}
pub(super) fn pipe(post: impl Fn(Edit) -> bool + Send + Sync + 'static) -> SyncSender<String> {
	pipe_with(post, |_| false)
}
pub(super) fn pipe_with(
	post: impl Fn(Edit) -> bool + Send + Sync + 'static,
	snapshot: impl Fn(String) -> bool + Send + 'static,
) -> SyncSender<String> {
	pipe_frames(post, snapshot, |_, _, _| false)
}
pub(super) fn pipe_frames(
	post: impl Fn(Edit) -> bool + Send + Sync + 'static,
	snapshot: impl Fn(String) -> bool + Send + 'static,
	raster: impl Fn([u32; 6], Option<[u32; 5]>, Vec<u32>) -> bool + Send + 'static,
) -> SyncSender<String> {
	let reply = std::sync::Arc::new(post);
	let (send, rx) = sync_channel::<String>(8);
	let r = reply.clone();
	thread::spawn(move || {
		let mut out = std::io::stdout().lock();
		for source in rx {
			if out
				.write_all(&(source.len() as u32).to_le_bytes())
				.and_then(|_| out.write_all(source.as_bytes()))
				.and_then(|_| out.flush())
				.is_err()
			{
				r(Edit::Disconnected);
				break;
			}
		}
	});
	thread::spawn(move || {
		let mut input = std::io::stdin().lock();
		let mut bytes = [0; 4];
		while input.read_exact(&mut bytes).is_ok() {
			let id = u32::from_le_bytes(bytes);
			if id == u32::MAX - 3 || id == u32::MAX - 4 {
				let mut header = [0u32; 6];
				if header
					.iter_mut()
					.any(|v| input.read_exact(&mut bytes).map(|_| *v = u32::from_le_bytes(bytes)).is_err())
				{
					break;
				}
				let [_, _, _, _, w, h] = header;
				if w > 4096 || h > 4096 || w * h > 4_194_304 {
					break;
				}
				let mut rect = [0; 5];
				let delta = if id == u32::MAX - 4 {
					if rect
						.iter_mut()
						.any(|v| input.read_exact(&mut bytes).map(|_| *v = u32::from_le_bytes(bytes)).is_err())
					{
						break;
					}
					let [base, x, y, r, b] = rect;
					if base == 0 || x > w || y > h || r > w - x || b > h - y {
						break;
					}
					Some(rect)
				} else {
					None
				};
				let mut pixels = vec![0u32; delta.map_or(w * h, |r| r[3] * r[4]) as usize];
				if pixels
					.iter_mut()
					.any(|v| input.read_exact(&mut bytes).map(|_| *v = u32::from_le_bytes(bytes)).is_err())
					|| !raster(header, delta, pixels)
				{
					break;
				}
				continue;
			}
			if id == u32::MAX - 2 {
				if input.read_exact(&mut bytes).is_err() {
					break;
				}
				let len = u32::from_le_bytes(bytes) as usize;
				if len > 2_000_000 {
					break;
				}
				let mut data = vec![0; len];
				if input.read_exact(&mut data).is_err() {
					break;
				}
				let Ok(s) = String::from_utf8(data) else { break };
				if !snapshot(s) {
					break;
				}
				continue;
			}
			let message = if id == u32::MAX - 1 {
				let mut data = [0u32; 18];
				if data
					.iter_mut()
					.any(|w| input.read_exact(&mut bytes).map(|_| *w = u32::from_le_bytes(bytes)).is_err())
				{
					break;
				}
				Edit::Inspection(data)
			} else {
				Edit::Feedback(id)
			};
			if !reply(message) {
				return;
			}
		}
		reply(Edit::Disconnected);
	});
	send
}
impl Studio {
	pub(super) fn connect(&mut self, reply: ReplyTo<Id, Edit>) {
		let send = channel(reply);
		self.preview = Some(Link {
			send,
			sent: None,
			waiting: false,
		});
		self.publish();
	}
	pub(super) fn publish(&mut self) {
		let Some(link) = &mut self.preview else { return };
		if link.waiting || link.sent == Some(self.design_epoch) {
			return;
		}
		if link.send.try_send(self.doc.encode(self.next)).is_err() {
			self.preview = None;
			self.status = "プレビュー切断".into();
			return;
		}
		link.sent = Some(self.design_epoch);
		link.waiting = true;
	}
	pub(super) fn feedback(&mut self, e: Edit, f: &mut Form<Id>) {
		if let Edit::Inspection(
			[
				id,
				win,
				page,
				group,
				x,
				y,
				w,
				h,
				text,
				cols,
				offset,
				scale,
				focus,
				on,
				pane,
				instance,
				lo,
				hi,
			],
		) = e
		{
			if self.previous.is_none() && !f.composing() {
				activate(self, f, Edit::Select(id));
			}
			let generation = u64::from(lo) | (u64::from(hi) << 32);
			let n = f32::from_bits;
			self.status = if group == 0 {
				format!("実行中 {win}/{page}  #{id}   配置未取得")
			} else {
				format!(
					"{win}/{page} @{instance}.{generation}  #{group} → #{id}   ({:.0}, {:.0})   {:.0} × {:.0} dip    欄 {:.0}    パネル {:.0} / {cols}列    スクロール {:.0}    {:.0}%    {} {}",
					n(x),
					n(y),
					n(w),
					n(h),
					n(text),
					n(pane),
					n(offset),
					n(scale) * 100.,
					if focus == 1 { "焦点" } else { "" },
					if on == 1 { "有効" } else { "無効" }
				)
			};
		} else if let Edit::Feedback(id) = e {
			match id {
				0 | u32::MAX => {
					if let Some(link) = &mut self.preview {
						link.waiting = false;
					}
					self.status = if id == 0 {
						"実行画面に反映済み"
					} else {
						"未反映  /  操作終了後に再試行、または再生成してください"
					}
					.into();
					self.publish();
				}
				_ if self.previous.is_none() && !f.composing() => activate(self, f, Edit::Select(id)),
				_ => self.status = format!("実行中  #{id}   /   編集を継続中"),
			}
		} else {
			self.preview = None;
			self.status = "プレビュー切断  /  ローカル編集を継続".into()
		}
	}
}
