mod empty;
// mod global;
mod small;
mod std_allocator;
#[cfg(test)]
pub mod testing;
mod tracking;
mod util;

pub(crate) mod strategy;

pub mod adapter;
pub mod block;
pub mod building_blocks;
pub mod combinator;
pub mod dynamic;
pub mod failing;
pub mod frame;
pub mod heap;
pub mod page;
pub mod policies;
mod primary;

use saga_core::{
	alloc::Layout,
	num::NonZero,
	ops::{Deref, DerefMut},
	ptr::{self, NonNull},
};

use saga_core::{
	cmp::usize,
	mem::{self, Alignment},
};

use crate::{boxed::Box, log};

pub use error::{AllocError, StdAllocError};
pub use saga_core::alloc::Allocator;

pub use adapter::{DerefAdapter, GlobalAllocAdapter, StdAllocatorAdapter};
pub use combinator::*;
pub use empty::Empty;
pub use failing::Failing as PanicAllocator;
pub use strategy::*;
pub use tracking::{Stats, TrackingAllocator};

#[cfg(any(feature = "std", test))]
pub use combinator::MutexAllocator;

#[cfg(feature = "allocator_api")]
pub use allocator_api2::alloc::Global as StdGlobal;

pub const DEBUG_INIT: u8 = 0x55;

pub type AllocResult = Result<NonNull<[u8]>, AllocError>;

// pub use global::Global;
pub use saga_core::alloc::Global;

pub trait TmpAllocatorScope {
	fn end(self);
}

pub trait AllocatorExt: Allocator {
	#[cfg_attr(debug_assertions, track_caller)]
	#[inline(always)]
	fn allocate_boxed<T>(&self, value: T) -> Result<Box<T, &Self>, AllocError> { Box::try_new_in(value, self) }

	#[cfg_attr(debug_assertions, track_caller)]
	#[inline]
	fn allocate_one<T>(&self) -> Result<NonNull<T>, AllocError> {
		Self::allocate(self, Layout::new::<T>()).map(|ptr| ptr.cast())
	}

	#[cfg_attr(debug_assertions, track_caller)]
	#[inline]
	unsafe fn deallocate_one<T>(&self, ptr: NonNull<T>) { self.deallocate(ptr.cast(), Layout::new::<T>()) }

	#[cfg_attr(debug_assertions, track_caller)]
	#[inline]
	fn allocate_array<T>(&self, n: usize) -> Result<NonNull<[T]>, AllocError> {
		let layout = Layout::array::<T>(n).or(Err(AllocError))?;
		Ok(NonNull::slice_from_raw_parts(
			Self::allocate(self, layout)?.cast::<T>(),
			n,
		))
	}

	#[cfg_attr(debug_assertions, track_caller)]
	#[inline]
	unsafe fn deallocate_array<T>(&self, ptr: NonNull<[T]>) {
		let Ok(layout) = Layout::array::<T>(ptr.len()) else { return };
		unsafe { self.deallocate(ptr.cast(), layout) }
	}

	#[cfg_attr(debug_assertions, track_caller)]
	#[inline]
	fn alloc_zeroed<T>(&self) -> Result<NonNull<T>, AllocError> {
		Self::allocate_zeroed(self, Layout::new::<T>()).map(|ptr| ptr.cast())
	}

	#[cfg_attr(debug_assertions, track_caller)]
	#[inline]
	fn alloc_with<T>(&self, value: T) -> Result<NonNull<T>, AllocError> {
		let ptr = AllocatorExt::allocate_one(self)?;
		unsafe { ptr::write(ptr.as_ptr(), value) };
		Ok(ptr)
	}

	#[cfg_attr(debug_assertions, track_caller)]
	#[inline]
	fn alloc_slice_copy<T>(&self, src: &[T]) -> Result<NonNull<[T]>, AllocError>
	where
		T: Copy,
	{
		let layout = Layout::for_value(src);
		let dst = self.allocate(layout)?.cast::<T>();
		unsafe { ptr::copy_nonoverlapping(src.as_ptr(), dst.as_ptr(), src.len()) };
		Ok(NonNull::slice_from_raw_parts(dst, src.len()))
	}

	#[cfg_attr(debug_assertions, track_caller)]
	#[inline]
	unsafe fn dealloc_slice<T>(&self, ptr: NonNull<[T]>) {
		unsafe {
			self.deallocate(
				ptr.cast(),
				Layout::from_size_align_unchecked(core::mem::size_of::<T>() * ptr.len(), core::mem::align_of::<T>()),
			)
		}
	}

	#[cfg_attr(debug_assertions, track_caller)]
	#[inline]
	fn allocate_str(&self, src: &str) -> Result<NonNull<str>, AllocError> {
		self.alloc_slice_copy(src.as_bytes()).map(|mut buffer| {
			// This is OK, because it already came in as str, so it is guaranteed to be utf8
			NonNull::from(unsafe { core::str::from_utf8_unchecked_mut(buffer.as_mut()) })
		})
	}

	/// # Safety
	/// - Caller must ensure that `ptr` was allocated by `self`
	/// - Caller must ensure that the length of the str is valid
	#[cfg_attr(debug_assertions, track_caller)]
	#[inline]
	unsafe fn deallocate_str(&self, ptr: NonNull<str>) {
		// SAFETY: Caller must ensure that `ptr` was allocated by `self` and len is valid.
		self.dealloc_slice(NonNull::slice_from_raw_parts(ptr.cast::<u8>(), (&*ptr.as_ptr()).len()))
	}

	#[cfg_attr(debug_assertions, track_caller)]
	#[inline]
	fn alloc_with_fn<F, T>(&self, f: F) -> Result<NonNull<T>, AllocError>
	where
		F: FnOnce() -> T,
	{
		#[inline(always)]
		unsafe fn inner_writer<T, F>(ptr: *mut T, f: F)
		where
			F: FnOnce() -> T,
		{
			// This function is translated as:
			// - allocate space for a T on the stack
			// - call f() with the return value being put onto this stack space
			// - memcpy from the stack to the heap
			//
			// Ideally we want LLVM to always realize that doing a stack
			// allocation is unnecessary and optimize the code so it writes
			// directly into the heap instead. It seems we get it to realize
			// this most consistently if we put this critical line into it's
			// own function instead of inlining it into the surrounding code.
			ptr::write(ptr, f());
		}

		unsafe {
			let ptr = self.allocate_one::<T>()?;
			inner_writer(ptr.as_ptr(), f);
			Ok(ptr)
		}
	}

	#[cfg_attr(debug_assertions, track_caller)]
	#[inline]
	fn alloc_debug(&self, layout: Layout, file: &'static str, line: u32) -> Result<NonNull<[u8]>, AllocError> {
		log::info!("Allocation called on {}:{}", file, line);
		Self::allocate(self, layout)
	}

	#[cfg_attr(debug_assertions, track_caller)]
	#[inline]
	fn alloc_debug_with<T>(&self, value: T, file: &'static str, line: u32) -> Result<NonNull<T>, AllocError> {
		let ptr = Self::alloc_debug(self, Layout::new::<T>(), file, line)?.cast::<T>();
		unsafe { ptr::write(ptr.as_ptr(), value) }
		Ok(ptr)
	}
}

impl<A: ?Sized + Allocator> AllocatorExt for A {}

pub trait NamedAllocator: Allocator + core::fmt::Display {}

impl<A: Allocator + core::fmt::Display> NamedAllocator for A {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, thiserror::Error)]
#[error("Operation not supported by this allocator")]
pub struct Unsupported;

// ? Should this be a trait or just an optional method on `Allocator`?
// ? Should the trait itself also be `unsafe` since it can potentially deallocate memory that is still in use if the caller is not careful with manual allocation or doesn't use smart pointers/collections/RAII?
pub trait Resettable {
	/// Resets the allocator, deallocating all memory.
	///
	/// This is the safe, recommended way to reset the allocator. The required `&mut self`
	/// ensures at compile time that no other references can exist, preventing
	/// dangling pointers.
	fn reset(&mut self, hint: ResetHint) -> Result<(), crate::allocator::Unsupported> {
		// This is safe because the exclusive borrow of `&mut self` guarantees
		// that the safety invariants of `reset_unchecked` are met.
		unsafe { self.reset_unchecked(hint) }
	}

	/// Resets the allocator without requiring an exclusive reference.
	/// Clears all allocations, returning the allocator to its initial state.
	///
	/// # Safety
	///
	/// This function is unsafe because it cannot guarantee that there are no
	/// live pointers into the allocator's memory. The caller MUST ensure that
	/// all previously allocated objects have been dropped and will not be accessed
	/// again before calling this function.
	unsafe fn reset_unchecked(&self, hint: ResetHint) -> Result<(), crate::allocator::Unsupported>;
}

#[macro_export]
macro_rules! delegate_resettable {
	($($field:ident),*) => {
		#[inline]
		fn reset(&mut self, mode: $crate::allocator::ResetHint) -> Result<(), $crate::allocator::Unsupported> {
			$(
				self.$field.reset(mode)?;
			)*

			Ok(())
		}

		#[inline]
		unsafe fn reset_unchecked(&self, mode: $crate::allocator::ResetHint) -> Result<(), $crate::allocator::Unsupported> {
			$(
				unsafe { self.$field.reset_unchecked(mode) }?;
			)*

			Ok(())
		}
	};
	(iter $field:ident) => {
		#[inline]
		fn reset(&mut self, mode: $crate::allocator::ResetHint) -> Result<(), $crate::allocator::Unsupported> {
			for alloc in self.$field.iter_mut() {
				alloc.reset(mode)?;
			}

			Ok(())
		}

		#[inline]
		unsafe fn reset_unchecked(&self, mode: $crate::allocator::ResetHint) -> Result<(), $crate::allocator::Unsupported> {
			for alloc in self.$field.iter() {
				unsafe { alloc.reset_unchecked(mode) }?;
			}

			Ok(())
		}
	};
	(self.$method:ident($($tt:tt),*)) => {
		#[inline]
		fn reset(&mut self, mode: $crate::allocator::ResetHint) -> Result<(), $crate::allocator::Unsupported> {
			$(
				self.method($($tt),*).reset(mode)?;
			)*

			Ok(())
		}

		#[inline]
		unsafe fn reset_unchecked(&self, mode: $crate::allocator::ResetHint) -> Result<(), $crate::allocator::Unsupported> {
			$(
				unsafe { self.method($($tt),*).reset_unchecked(mode) }?;
			)*

			Ok(())
		}
	};
}

pub trait Usage {
	/// Total bytes the allocator has available.
	fn capacity(&self) -> usize;
	/// Bytes currently allocated by the user.
	fn used(&self) -> usize;
	/// Bytes available for future allocations.
	fn remaining(&self) -> usize {
		// SAFETY: `used` must always be less than or equal to `capacity` or
		// the implementation of one of these methods is broken.
		unsafe { core::hint::assert_unchecked(self.capacity() >= self.used()) };
		self.capacity() - self.used()
	}
}

impl<A: Usage> Usage for &A {
	#[inline]
	fn capacity(&self) -> usize { (*self).capacity() }

	#[inline]
	fn used(&self) -> usize { (*self).used() }

	#[inline]
	fn remaining(&self) -> usize { (*self).remaining() }
}

#[macro_export]
macro_rules! delegate_usage {
	($($field:ident),*) => {
		#[inline]
		fn capacity(&self) -> usize { (0 $(+ self.$field.capacity())*) }

		#[inline]
		fn used(&self) -> usize { (0 $(+ self.$field.used())*) }

		#[inline]
		fn remaining(&self) -> usize { (0 $(+ self.$field.remaining())*) }
	};
	(iter $field:ident) => {
		#[inline]
		fn capacity(&self) -> usize { self.$field.iter().fold(0, |acc, alloc| acc + alloc.capacity()) }

		#[inline]
		fn used(&self) -> usize { self.$field.iter().fold(0, |acc, alloc| acc + alloc.used()) }

		#[inline]
		fn remaining(&self) -> usize { self.$field.iter().fold(0, |acc, alloc| acc + alloc.remaining()) }
	};
}

pub trait Owning {
	fn owns(&self, ptr: core::ptr::NonNull<u8>, layout: core::alloc::Layout) -> bool;
}

impl<A: Owning> Owning for &A {
	#[inline]
	fn owns(&self, ptr: NonNull<u8>, layout: Layout) -> bool { (*self).owns(ptr, layout) }
}

#[macro_export]
macro_rules! delegate_owning {
	($($field:ident),*) => {
		#[inline]
		fn owns(&self, ptr: core::ptr::NonNull<u8>, layout: core::alloc::Layout) -> bool {
			$(if self.$field.owns(ptr, layout) {
				return true;
			})*

			false
		}
	};
	(iter $field:ident) => {
		#[inline]
		fn owns(&self, ptr: core::ptr::NonNull<u8>, layout: core::alloc::Layout) -> bool {
			for alloc in self.$field.iter() {
				if alloc.owns(ptr, layout) {
					return true;
				}
			}

			false
		}
	};
}

/// This trait provides convenience methods for allocating memory and immediately
/// constructing a value within it, returning a mutable reference tied to the lifetime
/// of the allocator reference used.
///
/// It is primarily intended for allocators like arenas or stack allocators where
/// individual deallocation is not the primary mechanism for freeing memory.
/// The returned reference is valid until the allocator is reset, dropped, or
/// the specific memory region is otherwise invalidated according to the allocator's rules.
///
/// ## No `Drop`s
///
/// Objects that are bump-allocated will never have their [`Drop`] implementation
/// called &mdash; unless you do it manually yourself. This makes it relatively
/// easy to leak memory or other resources.
///
/// If you have a type which internally manages
///
/// * an allocation from the global heap (e.g. [`Vec<T>`]),
/// * open file descriptors (e.g. [`std::fs::File`]), or
/// * any other resource that must be cleaned up (e.g. an `mmap`)
///
/// and relies on its `Drop` implementation to clean up the internal resource,
/// then if you allocate that type with a `Bump`, you need to find a new way to
/// clean up after it yourself.
///
/// Potential solutions are:
///
/// * Using [`saga_alloc::boxed::Box::new_in`] instead of [`Managed::allocatte`], that
///   will drop wrapped values similarly to [`alloc::boxed::Box`]. Note that this
///   requires enabling the `"boxed"` Cargo feature for this crate. **This is
///   often the easiest solution.**
///
/// * Calling [`drop_in_place`][drop_in_place] or using
///   [`core::mem::ManuallyDrop`][manuallydrop] to manually drop these types.
///
/// * Using [`saga_alloc::collections::Vec`] instead of [`alloc::vec::Vec`].
///
/// * Avoiding allocating these problematic types using the `Managed` methods.
///
/// Note that not calling `Drop` is memory safe! Destructors are never
/// guaranteed to run in Rust, you can't rely on them for enforcing memory
/// safety.
///
/// [`Drop`]: core::ops::Drop
/// [`std::fs::File`]: std::fs::File
/// [`saga_alloc::collections::Vec`]: saga_alloc::collections::Vec
/// [`alloc::vec::Vec`]: alloc::vec::Vec
/// [manuallydrop]: core::mem::ManuallyDrop
/// [drop_in_place]: core::ptr::drop_in_place
///
/// # Safety
///
/// This trait is marked `unsafe` because **implementing it** requires the allocator
/// type to uphold guarantees beyond the standard [`Allocator`] trait, which the Rust
/// compiler cannot verify. Specifically:
///
/// 1.  **Aliasing Guarantee:** The implementor must guarantee that their allocator's
///     internal mechanisms (likely involving `unsafe` code and potentially `UnsafeCell`)
///     correctly manage memory to ensure that returning a `&mut T` tied to the
///     lifetime of `&self` does not violate Rust's borrowing rules. The implementor
///     promises that even though the method takes `&self`, the returned `&mut T`
///     will have exclusive access to that specific memory location for its lifetime.
///     The mere presence of standard interior mutability ([`Cell`], [`Mutex`]) is **not**
///     sufficient; the implementor's internal `unsafe` logic must correctly handle
///     pointer provenance and exclusivity.
///
/// 2.  **Lifetime Guarantee:** While the returned `&mut T` is tied to `&self`, the
///     implementor must ensure that the underlying memory remains valid for that
///     duration *unless* explicitly invalidated by other operations allowed by the
///     allocator's specific API (e.g., calling [`reset`] on a [`Resettable`] allocator).
///
/// Because the implementor guarantees these conditions via `unsafe impl Managed`,
/// the **methods provided by this trait can be safely called by the end-user.**
/// The safety burden lies entirely with the allocator's author.
///
/// Note: Like the standard [`Allocator`] trait, allocators implementing `Managed` are
/// generally not responsible for calling the destructor of `T`. Proper dropping requires
/// mechanisms like [`Box::new_in`] or manual calls to [`core::ptr::drop_in_place`]. Using the
/// references returned by this trait after the allocator is reset or dropped leads
/// to Undefined Behavior.
///
/// [`Allocator`]: saga_core::alloc::Allocator
/// [`Cell`]: core::cell::Cell
/// [`Mutex`]: std::sync::Mutex
/// [`ManuallyDrop`]: core::mem::ManuallyDrop
/// [`reset`]: Resettable::reset
/// [`forget`]: core::mem::forget
#[allow(clippy::mut_from_ref)]
pub unsafe trait Managed: Allocator {
	fn allocate<T>(&self, value: T) -> &mut T { self.allocate_with(|| value) }

	fn try_allocate<T>(&self, value: T) -> Result<&mut T, AllocError> { self.try_allocate_with(|| value) }

	#[inline(always)]
	fn allocate_with<F, T>(&self, f: F) -> &mut T
	where
		F: FnOnce() -> T,
	{
		self.try_allocate_with(f).unwrap_or_else(|_| oom(Layout::new::<T>()))
	}

	#[inline(always)]
	fn try_allocate_with<F, T>(&self, f: F) -> Result<&mut T, AllocError>
	where
		F: FnOnce() -> T,
	{
		const {
			debug_assert!(
				!core::mem::needs_drop::<T>(),
				"Managed allocators don't call Drop on allocated values; allocating a type that needs Drop may lead to memory/resource leaks. Consider using Box::new_in"
			)
		};

		#[inline(always)]
		unsafe fn inner_writer<T, F>(ptr: NonNull<T>, f: F)
		where
			F: FnOnce() -> T,
		{
			// This function is translated as:
			// - allocate space for a T on the stack
			// - call f() with the return value being put onto this stack space
			// - memcpy from the stack to the heap
			//
			// Ideally we want LLVM to always realize that doing a stack
			// allocation is unnecessary and optimize the code so it writes
			// directly into the heap instead. It seems we get it to realize
			// this most consistently if we put this critical line into it's
			// own function instead of inlining it into the surrounding code.
			ptr.write(f());
		}

		//SAFETY: Self-contained:
		// `ptr` is allocated for `T` and then a `T` is written.
		let layout = Layout::new::<T>();
		let mut ptr = Allocator::allocate(self, layout)?.cast::<T>();

		unsafe {
			inner_writer(ptr, f);
			Ok(ptr.as_mut())
		}
	}
}

pub fn oom(layout: Layout) -> ! { ::alloc::alloc::handle_alloc_error(layout) }

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AllocatorError {
	OutOfMemory,
	InvalidPointer,
	InvalidLayout,
	Unimplemented,
}

impl From<AllocatorError> for AllocError {
	#[inline(always)]
	fn from(_: AllocatorError) -> Self { AllocError }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ResetHint {
	/// Releases all allocated memory used by the allocator and resets it's internal state.
	/// For fixed/borrowed buffer allocators, this will just reset the internal state
	Release,
	/// Resets the arena, but retains the current capacity.
	#[default]
	RetainCapacity,
	/// This is the same as `RetainCapacity`, but the memory will be shrunk to
	/// this value if it exceeds the limit.
	RetainWithCapacity(NonZero<usize>),
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MemoryInit {
	#[default]
	Uninit,
	Zeroed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum ResizeOp {
	Grow,
	Shrink,
}

impl ResizeOp {
	/// Returns `Some(ResizeOp)` if the sizes are different, otherwise `None`.
	#[inline]
	pub const fn new(old_size: usize, new_size: usize) -> Option<Self> {
		if new_size == old_size {
			None
		} else if new_size > old_size {
			Some(Self::Grow)
		} else {
			Some(Self::Shrink)
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrowDirection {
	#[doc(alias = "Upward")]
	Forward,
	#[doc(alias = "Downward")]
	Backward,
}

impl GrowDirection {
	#[allow(non_upper_case_globals)]
	pub const Upward: Self = Self::Forward;
	#[allow(non_upper_case_globals)]
	pub const Downward: Self = Self::Backward;
}

// region: ZST-aware allocator

static ZST_ADDR: usize = 0xdeadbeef;

const ZST_PTR: NonNull<u8> = unsafe { NonNull::new_unchecked((&raw const ZST_ADDR).cast::<u8>().cast_mut()) };

pub struct ZstAwareAllocator<A>(pub A);

impl<A> Deref for ZstAwareAllocator<A> {
	type Target = A;

	#[inline(always)]
	fn deref(&self) -> &Self::Target { &self.0 }
}

impl<A> DerefMut for ZstAwareAllocator<A> {
	#[inline(always)]
	fn deref_mut(&mut self) -> &mut Self::Target { &mut self.0 }
}

unsafe impl<A: Allocator> Allocator for ZstAwareAllocator<A> {
	#[inline(always)]
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		if layout.size() == 0 {
			return Ok(NonNull::slice_from_raw_parts(ZST_PTR, 0));
		}

		self.0.allocate(layout)
	}

	#[inline(always)]
	fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		if layout.size() == 0 {
			return Ok(NonNull::slice_from_raw_parts(ZST_PTR, 0));
		}

		self.0.allocate_zeroed(layout)
	}

	#[inline(always)]
	unsafe fn grow(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		if old_layout.size() == 0 {
			// Note: `self.allocate` handles `new.size() == 0`
			return Allocator::allocate(self, new_layout);
		}

		self.0.grow(ptr, old_layout, new_layout)
	}

	#[inline(always)]
	unsafe fn grow_zeroed(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		if old_layout.size() == 0 {
			// Note: `self.allocate_zeroed` handles `new.size() == 0`
			return Allocator::allocate_zeroed(self, new_layout);
		}

		self.0.grow_zeroed(ptr, old_layout, new_layout)
	}

	#[inline(always)]
	unsafe fn shrink(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		if new_layout.size() == 0 {
			// Note: `self.deallocate` handles `old.size() == 0`
			Allocator::deallocate(self, ptr, old_layout);
			return Ok(NonNull::slice_from_raw_parts(ZST_PTR, 0));
		}

		self.0.shrink(ptr, old_layout, new_layout)
	}

	#[inline(always)]
	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
		if layout.size() == 0 {
			return;
		}

		self.0.deallocate(ptr, layout)
	}
}

// endregion: ZST-aware allocator

const fn calc_padding_with_header(addr: usize, align: Alignment, header_size: usize) -> usize {
	let mask = align.as_usize() - 1;
	let modulo = addr & mask;
	let is_aligned = modulo == 0;

	let mut padding = match is_aligned {
		true => {
			debug_assert!(mem::is_aligned_to(addr, align));
			0
		},
		// calculate the padding needed to align the address
		false => {
			debug_assert!(!mem::is_aligned_to(addr, align));
			align.as_usize() - modulo
		},
	};

	let align = align.as_usize();

	if padding < header_size {
		let needed_space = header_size - padding;
		if needed_space & mask == 0 {
			padding += align * (needed_space / align);
		} else {
			padding += align * (1 + (needed_space / align));
		}
	}

	padding
}

pub mod error {
	#[cfg(feature = "allocator_api")]
	pub use allocator_api2::alloc::AllocError as StdAllocError;
	#[cfg(not(feature = "allocator_api"))]
	pub use saga_core::alloc::AllocError as StdAllocError;

	pub use saga_core::alloc::AllocError;

	use crate::log;

	#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, thiserror::Error)]
	pub enum LayoutError {
		// MaxSizeExceeded,
		#[error("Arithmetic overflow or isize::MAX exceeded")]
		Overflow,
		#[error("Invalid alignment {0}")]
		InvalidAlignment(usize),
		#[error("Invalid size {0}")]
		InvalidSize(usize),
	}

	pub use LayoutError::{InvalidAlignment, InvalidSize, Overflow};

	#[inline(always)]
	#[must_use]
	#[track_caller]
	pub fn oom() -> AllocError {
		log::warn!("Allocator is out of memory");
		AllocError
	}

	#[inline(always)]
	#[must_use]
	#[track_caller]
	pub fn out_of_bounds() -> AllocError {
		log::warn!("Out of bounds memory address passed to allocator");
		AllocError
	}

	#[inline(always)]
	#[must_use]
	#[track_caller]
	pub fn invalid_layout(err: LayoutError) -> AllocError {
		log::warn!("Invalid layout passed to allocator: {err}");
		AllocError
	}

	#[inline(always)]
	#[must_use]
	#[track_caller]
	pub fn unsupported_alignment(align: usize) -> AllocError {
		log::warn!("Unsupported alignment {align} passed to allocator");
		AllocError
	}

	#[inline(always)]
	#[must_use]
	#[track_caller]
	pub fn dangling_pointer() -> AllocError {
		log::warn!("Dangling pointer passed to allocator"); // "Pointer is either dangling or allocated by another allocator"
		AllocError
	}

	#[inline(always)]
	#[must_use]
	#[track_caller]
	pub fn custom(msg: core::fmt::Arguments) -> AllocError {
		log::warn!("Allocator error: {msg}");
		AllocError
	}
}

#[cfg(all(feature = "std", test))]
mod allocator_scope {
	#![allow(unused)]

	use saga_core::cell::Cell;

	#[repr(u8)]
	#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
	pub enum AllocatorType {
		Arena,
		Buddy,
		FreeList,
		Heap,
		Page,
		Pool,
		Stack,
	}

	thread_local! {
		pub static ALLOCATOR: Cell<Option<AllocatorType>> = Cell::new(None);
	}

	pub struct AllocatorScope<F: Fn(Option<AllocatorType>) -> Option<AllocatorType>> {
		stack: F,
		previous: Option<AllocatorType>,
	}

	impl<F: Fn(Option<AllocatorType>) -> Option<AllocatorType>> AllocatorScope<F> {
		pub fn new(
			allocator_type: AllocatorType,
		) -> AllocatorScope<impl Fn(Option<AllocatorType>) -> Option<AllocatorType>> {
			AllocatorScope {
				previous: ALLOCATOR.replace(Some(allocator_type)),
				stack: |allocator_type| {
					ALLOCATOR.set(allocator_type);
					None
				},
			}
		}

		pub fn new_in(allocator_type: AllocatorType, stack: F) -> Self {
			Self {
				previous: stack(Some(allocator_type)),
				stack,
			}
		}
	}

	impl<F: Fn(Option<AllocatorType>) -> Option<AllocatorType>> Drop for AllocatorScope<F> {
		fn drop(&mut self) { (self.stack)(self.previous); }
	}

	struct Allocators {}

	unsafe impl alloc::alloc::GlobalAlloc for Allocators {
		unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 { todo!() }

		unsafe fn dealloc(&self, ptr: *mut u8, layout: std::alloc::Layout) { todo!() }
	}

	// #[global_allocator]
	// static ALLOCATORS: Allocators = Allocators {};
}
