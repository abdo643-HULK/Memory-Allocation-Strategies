#![allow(unused)]

pub const DEFAULT_RAM_SIZE: usize = 512 * 1024 * 1024; // 512 MB

fn ram_size() -> usize { DEFAULT_RAM_SIZE }

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Void {}

pub mod sync {
	use super::Void;

	use saga_core::{ptr::NonNull, time::Duration};

	#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
	pub struct Semaphore(Void);

	impl Semaphore {
		pub unsafe fn new_in_place(this: NonNull<Self>, count: usize) {}
		pub fn acquire(&self) -> bool { false }
		pub fn acquire_for(&self, timeout: Duration) -> bool { false }
		pub fn acquire_many(&self, count: usize) -> bool { false }
		pub fn release(&self, count: usize) -> bool { false }
	}
}
