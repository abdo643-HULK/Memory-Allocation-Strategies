use saga_core::{alloc::Layout, fmt::Debug, marker::PhantomData, ptr::NonNull};

use crate::{
	AllocResult,
	Allocator,
	Owning,
	Resettable,
	Usage,
	allocator::{
		Global,
		strategy::fixed::{BorrowedBufferAllocator, policies},
	},
	delegate_owning,
	delegate_resettable,
	delegate_usage,
	log,
};

macro_rules! log {
    ($target: expr, $($arg:tt)*) => {
        match $target {
            Some(target) => log::log!(target: target, $($arg)*),
            None => log::log!($($arg)*),
        }
    };
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LoggingAllocator<'a, A, Success = log_level::Debug, Failure = log_level::Error> {
	pub parent: A,
	pub target: Option<&'a str>,
	_marker: PhantomData<(Success, Failure)>,
}

static_assertions::assert_impl_all!(LoggingAllocator<Global>: Allocator, Send, Sync);
static_assertions::assert_impl_all!(LoggingAllocator<&BorrowedBufferAllocator<'_, policies::ThreadSafe>>: Allocator, Send, Sync);
static_assertions::assert_impl_all!(LoggingAllocator<&BorrowedBufferAllocator<'_, policies::Local>>: Allocator);
static_assertions::assert_not_impl_all!(LoggingAllocator<&BorrowedBufferAllocator<'_, policies::Local>>: Send, Sync);

impl<'a, A, Success, Failure> LoggingAllocator<'a, A, Success, Failure> {
	#[inline]
	pub const fn new(alloc: A) -> Self {
		Self {
			parent: alloc,
			target: None,
			_marker: PhantomData,
		}
	}

	#[inline]
	pub const fn with_target(alloc: A, target: &'a str) -> Self {
		Self {
			parent: alloc,
			target: Some(target),
			_marker: PhantomData,
		}
	}
}

impl<A: Unpin, Success, Failure> Unpin for LoggingAllocator<'_, A, Success, Failure> {}

unsafe impl<A: Allocator, Success: LogLevel, Failure: LogLevel> Allocator
	for LoggingAllocator<'_, A, Success, Failure>
{
	#[track_caller]
	#[inline(never)]
	fn allocate(&self, layout: Layout) -> AllocResult {
		match self.parent.allocate(layout) {
			Ok(ptr) => {
				log!(
					self.target,
					Success::LOG_LEVEL,
					"alloc - success - layout: {:?}",
					layout
				);
				Ok(ptr)
			},
			Err(err) => {
				log!(
					self.target,
					Failure::LOG_LEVEL,
					"alloc - failure: AllocError - layout: {:?}",
					layout
				);
				Err(err)
			},
		}
	}

	#[track_caller]
	#[inline(never)]
	fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, crate::AllocError> {
		match self.parent.allocate_zeroed(layout) {
			Ok(ptr) => {
				log!(
					self.target,
					Success::LOG_LEVEL,
					"allocate_zeroed - success - layout: {:?}",
					layout
				);
				Ok(ptr)
			},
			Err(err) => {
				log!(
					self.target,
					Failure::LOG_LEVEL,
					"allocate_zeroed - failure: AllocError - layout: {:?}",
					layout
				);
				Err(err)
			},
		}
	}

	#[track_caller]
	#[inline(never)]
	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
		unsafe { self.parent.deallocate(ptr, layout) };
		log!(self.target, Success::LOG_LEVEL, "deallocate - layout: {:?}", layout);
	}

	#[track_caller]
	#[inline(never)]
	unsafe fn reallocate(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, saga_core::alloc::AllocError> {
		match unsafe { self.parent.reallocate(ptr, old_layout, new_layout) } {
			Ok(ptr) => {
				log!(
					self.target,
					Success::LOG_LEVEL,
					"reallocate - success - old_layout: {:?}, new_layout: {:?}",
					old_layout,
					new_layout
				);
				Ok(ptr)
			},
			Err(err) => {
				log!(
					self.target,
					Failure::LOG_LEVEL,
					"reallocate - failure: AllocError - old_layout: {:?}, new_layout: {:?}",
					old_layout,
					new_layout
				);
				Err(err)
			},
		}
	}

	#[track_caller]
	#[inline(never)]
	unsafe fn reallocate_zeroed(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, saga_core::alloc::AllocError> {
		match unsafe { self.parent.reallocate_zeroed(ptr, old_layout, new_layout) } {
			Ok(ptr) => {
				log!(
					self.target,
					Success::LOG_LEVEL,
					"reallocate - success - old_layout: {:?}, new_layout: {:?}",
					old_layout,
					new_layout
				);
				Ok(ptr)
			},
			Err(err) => {
				log!(
					self.target,
					Failure::LOG_LEVEL,
					"reallocate - failure: AllocError - old_layout: {:?}, new_layout: {:?}",
					old_layout,
					new_layout
				);
				Err(err)
			},
		}
	}

	#[track_caller]
	#[inline(never)]
	unsafe fn grow(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, crate::AllocError> {
		match unsafe { self.parent.grow(ptr, old_layout, new_layout) } {
			Ok(ptr) => {
				log!(
					self.target,
					Success::LOG_LEVEL,
					"grow - success - old_layout: {:?}, new_layout: {:?}",
					old_layout,
					new_layout
				);
				Ok(ptr)
			},
			Err(err) => {
				log!(
					self.target,
					Failure::LOG_LEVEL,
					"grow - failure: AllocError - old_layout: {:?}, new_layout: {:?}",
					old_layout,
					new_layout
				);
				Err(err)
			},
		}
	}

	#[track_caller]
	#[inline(never)]
	unsafe fn grow_zeroed(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, crate::AllocError> {
		match unsafe { self.parent.grow_zeroed(ptr, old_layout, new_layout) } {
			Ok(ptr) => {
				log!(
					self.target,
					Success::LOG_LEVEL,
					"grow_zeroed - success - old_layout: {:?}, new_layout: {:?}",
					old_layout,
					new_layout
				);
				Ok(ptr)
			},
			Err(err) => {
				log!(
					self.target,
					Failure::LOG_LEVEL,
					"grow_zeroed - failure: AllocError - old_layout: {:?}, new_layout: {:?}",
					old_layout,
					new_layout
				);
				Err(err)
			},
		}
	}

	#[track_caller]
	#[inline(never)]
	unsafe fn shrink(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, crate::AllocError> {
		match unsafe { self.parent.shrink(ptr, old_layout, new_layout) } {
			Ok(ptr) => {
				log!(
					self.target,
					Success::LOG_LEVEL,
					"shrink - success - old_layout: {:?}, new_layout: {:?}",
					old_layout,
					new_layout
				);
				Ok(ptr)
			},
			Err(err) => {
				log!(
					self.target,
					Failure::LOG_LEVEL,
					"shrink - failure: AllocError - old_layout: {:?}, new_layout: {:?}",
					old_layout,
					new_layout
				);
				Err(err)
			},
		}
	}

	#[track_caller]
	#[inline(never)]
	unsafe fn resize(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: core::num::NonZero<usize>,
	) -> Result<(), saga_core::alloc::AllocError> {
		match unsafe { self.parent.resize(ptr, layout, new_size) } {
			Ok(_) => {
				log!(
					self.target,
					Success::LOG_LEVEL,
					"resize - success - old_size: {}, new_size: {}",
					layout.size(),
					new_size.get()
				);
				Ok(())
			},
			Err(err) => {
				log!(
					self.target,
					Failure::LOG_LEVEL,
					"resize - failure: AllocError - old_size: {}, new_size: {}",
					layout.size(),
					new_size.get()
				);
				Err(err)
			},
		}
	}

	#[track_caller]
	#[inline(never)]
	unsafe fn resize_zeroed(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: core::num::NonZero<usize>,
	) -> Result<(), saga_core::alloc::AllocError> {
		match unsafe { self.parent.resize_zeroed(ptr, layout, new_size) } {
			Ok(_) => {
				log!(
					self.target,
					Success::LOG_LEVEL,
					"resize_zeroed - success - old_size: {}, new_size: {}",
					layout.size(),
					new_size.get()
				);
				Ok(())
			},
			Err(err) => {
				log!(
					self.target,
					Failure::LOG_LEVEL,
					"resize_zeroed - failure: AllocError - old_size: {}, new_size: {}",
					layout.size(),
					new_size.get()
				);
				Err(err)
			},
		}
	}

	#[track_caller]
	#[inline(never)]
	unsafe fn grow_in_place(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: core::num::NonZero<usize>,
	) -> Result<(), saga_core::alloc::AllocError> {
		match unsafe { self.parent.grow_in_place(ptr, layout, new_size) } {
			Ok(()) => {
				log!(
					self.target,
					Success::LOG_LEVEL,
					"grow_in_place - success - old_size: {}, new_size: {}",
					layout.size(),
					new_size.get()
				);
				Ok(())
			},
			Err(err) => {
				log!(
					self.target,
					Failure::LOG_LEVEL,
					"grow_in_place - failure: AllocError - old_size: {}, new_size: {}",
					layout.size(),
					new_size.get()
				);
				Err(err)
			},
		}
	}

	#[track_caller]
	#[inline(never)]
	unsafe fn grow_zeroed_in_place(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: core::num::NonZero<usize>,
	) -> Result<(), saga_core::alloc::AllocError> {
		match unsafe { self.parent.grow_zeroed_in_place(ptr, layout, new_size) } {
			Ok(()) => {
				log!(
					self.target,
					Success::LOG_LEVEL,
					"grow_zeroed_in_place - success - old_size: {}, new_size: {}",
					layout.size(),
					new_size.get()
				);
				Ok(())
			},
			Err(err) => {
				log!(
					self.target,
					Failure::LOG_LEVEL,
					"grow_zeroed_in_place - failure: AllocError - old_size: {}, new_size: {}",
					layout.size(),
					new_size.get()
				);
				Err(err)
			},
		}
	}

	#[track_caller]
	#[inline(never)]
	unsafe fn shrink_in_place(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: core::num::NonZero<usize>,
	) -> Result<(), saga_core::alloc::AllocError> {
		match unsafe { self.parent.shrink_in_place(ptr, layout, new_size) } {
			Ok(()) => {
				log!(
					self.target,
					Success::LOG_LEVEL,
					"shrink_in_place - success - old_size: {}, new_size: {}",
					layout.size(),
					new_size.get()
				);
				Ok(())
			},
			Err(err) => {
				log!(
					self.target,
					Failure::LOG_LEVEL,
					"shrink_in_place - failure: AllocError - old_size: {}, new_size: {}",
					layout.size(),
					new_size.get()
				);
				Err(err)
			},
		}
	}
}

impl<A: Resettable, S, F> Resettable for LoggingAllocator<'_, A, S, F> {
	delegate_resettable!(parent);
}

impl<A: Owning, S, F> Owning for LoggingAllocator<'_, A, S, F> {
	delegate_owning!(parent);
}

impl<A: Usage, S, F> Usage for LoggingAllocator<'_, A, S, F> {
	delegate_usage!(parent);
}

impl<A: Allocator + Debug, Success: LogLevel, Failure: LogLevel> Debug for LoggingAllocator<'_, A, Success, Failure> {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("LoggingAllocatar")
			.field("alloc", &self.parent)
			.field("success_log_level", &Success::as_text())
			.field("failure_log_level", &Failure::as_text())
			.finish()
	}
}

pub trait LogLevel: sealed::Sealed {
	#[doc(hidden)]
	const LOG_LEVEL: log::Level;

	fn as_text() -> &'static str;
}

pub mod log_level {
	use crate::log;

	use super::LogLevel;

	#[derive(Debug)]
	pub struct Error;
	impl LogLevel for Error {
		const LOG_LEVEL: log::Level = log::Level::Error;

		fn as_text() -> &'static str { "Error" }
	}

	/// The "warn" level.
	///
	/// Designates hazardous situations.
	pub struct Warn;
	impl LogLevel for Warn {
		const LOG_LEVEL: log::Level = log::Level::Warn;

		fn as_text() -> &'static str { "Warning" }
	}

	/// The "info" level.
	///
	/// Designates useful information.
	pub struct Info;
	impl LogLevel for Info {
		const LOG_LEVEL: log::Level = log::Level::Info;

		fn as_text() -> &'static str { "Info" }
	}

	/// The "debug" level.
	///
	/// Designates lower priority information.
	pub struct Debug;
	impl LogLevel for Debug {
		const LOG_LEVEL: log::Level = log::Level::Debug;

		fn as_text() -> &'static str { "Debug" }
	}

	/// The "trace" level.
	///
	/// Designates very low priority, often extremely verbose, information.
	pub struct Trace;
	impl LogLevel for Trace {
		const LOG_LEVEL: log::Level = log::Level::Trace;

		fn as_text() -> &'static str { "Trace" }
	}
}

mod sealed {
	use super::log_level;

	pub trait Sealed {}

	impl Sealed for log_level::Error {}
	impl Sealed for log_level::Warn {}
	impl Sealed for log_level::Info {}
	impl Sealed for log_level::Debug {}
	impl Sealed for log_level::Trace {}
}
