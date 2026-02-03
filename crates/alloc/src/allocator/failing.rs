use saga_core::{alloc::Layout, marker::PhantomData, ptr::NonNull};

use crate::{AllocError, Allocator};

pub use panic_mode::Mode;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[doc(alias = "Panic")]
pub struct Failing<M: panic_mode::Mode = panic_mode::Always>(PhantomData<M>);

impl<M: panic_mode::Mode> Failing<M> {
	pub const fn new() -> Self { Self(PhantomData) }

	const fn active() -> bool {
		match M::MODE {
			PanicMode::Always => true,
			PanicMode::DebugOnly => cfg!(debug_assertions),
			PanicMode::Never => false,
		}
	}
}

unsafe impl<M: Mode> Allocator for Failing<M> {
	#[inline]
	fn allocate(&self, _layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		match const { Self::active() } {
			true => panic!("Panic allocator does not support allocation"),
			false => Err(AllocError),
		}
	}

	unsafe fn resize(
		&self,
		_ptr: NonNull<u8>,
		_layout: Layout,
		_new_size: core::num::NonZero<usize>,
	) -> Result<(), AllocError> {
		match const { Self::active() } {
			true => panic!("Panic allocator does not support resizing"),
			false => Err(AllocError),
		}
	}

	unsafe fn reallocate(
		&self,
		_ptr: NonNull<u8>,
		_old_layout: Layout,
		_new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		match const { Self::active() } {
			true => panic!("Panic allocator does not support reallocation"),
			false => Err(AllocError),
		}
	}

	#[inline]
	unsafe fn deallocate(&self, _ptr: NonNull<u8>, _layout: Layout) {
		if const { Self::active() } {
			panic!("Panic allocator does not support deallocation")
		}
	}
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PanicMode {
	#[default]
	/// Panic in both debug and release builds.
	Always,
	/// Panic in debug builds, but return `Err(AllocError)` in release builds.
	DebugOnly,
	/// Never panic, always return `Err(AllocError)`.
	/// This is mostly useful for testing purposes.
	/// Note that this mode is not recommended for production use, as it may lead to silent failures.
	/// Use with caution.
	Never,
}

pub mod panic_mode {
	use crate::allocator::failing::PanicMode;

	pub trait Mode: sealed::Sealed {
		#[doc(hidden)]
		const MODE: PanicMode;
	}

	#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
	pub struct Always;
	impl Mode for Always {
		const MODE: PanicMode = PanicMode::Always;
	}

	#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
	pub struct DebugOnly;
	impl Mode for DebugOnly {
		const MODE: PanicMode = PanicMode::DebugOnly;
	}

	#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
	pub struct Never;
	impl Mode for Never {
		const MODE: PanicMode = PanicMode::Never;
	}

	mod sealed {
		pub trait Sealed {}
		impl Sealed for super::Always {}
		impl Sealed for super::DebugOnly {}
		impl Sealed for super::Never {}
	}
}
