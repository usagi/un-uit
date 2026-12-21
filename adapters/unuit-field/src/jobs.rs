//! One worker per active command. No runtime, polling timer or idle thread.
use std::sync::{
	Arc, Mutex,
	atomic::{AtomicBool, Ordering},
	mpsc,
};
struct Shared {
	stop: AtomicBool,
	progress: Mutex<Option<String>>,
	wake: Box<dyn Fn() + Send + Sync>,
}
pub struct Context(Arc<Shared>);
impl Context {
	pub fn cancelled(&self) -> bool {
		self.0.stop.load(Ordering::Acquire)
	}
	pub fn report(&self, status: impl Into<String>) {
		let value = status.into();
		*self.0.progress.lock().unwrap() = Some(value);
		(self.0.wake)()
	}
}
#[derive(Debug, PartialEq, Eq)]
pub enum Update<T> {
	Progress(String),
	Done(T),
	Panicked,
}
pub struct Job<T> {
	shared: Arc<Shared>,
	rx: mpsc::Receiver<Update<T>>,
	done: bool,
}
impl<T: Send + 'static> Job<T> {
	pub fn spawn(wake: impl Fn() + Send + Sync + 'static, work: impl FnOnce(Context) -> T + Send + 'static) -> std::io::Result<Self> {
		let shared = Arc::new(Shared {
			stop: AtomicBool::new(false),
			progress: Mutex::new(None),
			wake: Box::new(wake),
		});
		let copy = shared.clone();
		let (tx, rx) = mpsc::sync_channel(1);
		std::thread::Builder::new().spawn(move || {
			let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(Context(copy.clone()))));
			let _ = tx.send(result.map_or(Update::Panicked, Update::Done));
			(copy.wake)();
		})?;
		Ok(Self { shared, rx, done: false })
	}
}
impl<T> Job<T> {
	pub fn cancel(&self) {
		self.shared.stop.store(true, Ordering::Release)
	}
	/// Consume at most one update per wake. Take progress first so that a
	/// concurrent finish cannot lose its wake while progress is being read.
	pub fn poll(&mut self) -> Option<Update<T>> {
		if self.done {
			return None;
		}
		let progress = self.shared.progress.lock().unwrap().take();
		match self.rx.try_recv() {
			Ok(v) => {
				self.done = true;
				Some(v)
			}
			Err(mpsc::TryRecvError::Empty) => progress.map(Update::Progress),
			Err(mpsc::TryRecvError::Disconnected) => {
				self.done = true;
				Some(Update::Panicked)
			}
		}
	}
}
impl<T> Drop for Job<T> {
	fn drop(&mut self) {
		self.cancel()
	}
}
#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn final_survives_progress_and_cancel() {
		let (tx, rx) = mpsc::channel();
		let (go, wait) = mpsc::channel();
		let mut job = Job::spawn(
			move || {
				let _ = tx.send(());
			},
			move |ctx| {
				ctx.report("one");
				ctx.report("two");
				wait.recv().unwrap();
				ctx.cancelled()
			},
		)
		.unwrap();
		rx.recv().unwrap();
		rx.recv().unwrap();
		assert_eq!(job.poll(), Some(Update::Progress("two".into())));
		job.cancel();
		go.send(()).unwrap();
		rx.recv().unwrap();
		assert_eq!(job.poll(), Some(Update::Done(true)));
		assert_eq!(job.poll(), None);
	}
}
