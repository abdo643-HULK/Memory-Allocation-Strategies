mod global;

pub mod clone;
pub mod convert;
pub mod iter;

use core::{
	hint::unreachable_unchecked,
	num::NonZero,
	ptr::{self, NonNull},
};

use core::fmt::{self, Display};

pub use core::alloc::*;

pub use self::{
	clone::CloneIn,
	convert::{FromIn, IntoIn},
	global::Global,
	iter::{CollectIn, FromIteratorIn},
};

use crate::mem::Alignment;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AllocError;

impl Display for AllocError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str("memory allocation failed") }
}

impl core::error::Error for AllocError {}

pub trait LayoutExt: Sized {
	fn repeat(&self, n: usize) -> Result<(Self, usize), LayoutError>;

	fn repeat_packed(&self, count: usize) -> Result<Self, LayoutError>;

	fn padding_needed_for(&self, align: Alignment) -> usize;
}

const fn layout_error() -> LayoutError {
	let Err(err) = Layout::from_size_align(usize::MAX, 0) else { unsafe { unreachable_unchecked() } };
	err
}

impl LayoutExt for Layout {
	#[inline]
	fn repeat(&self, n: usize) -> Result<(Self, usize), LayoutError> { layout_repeat(self, n) }

	#[inline]
	fn repeat_packed(&self, n: usize) -> Result<Self, LayoutError> { layout_repeat_packed(self, n) }

	#[inline]
	fn padding_needed_for(&self, align: Alignment) -> usize { layout_padding_needed_for(self, align) }
}

/// Creates a layout describing the record for `n` instances of
/// `self`, with a suitable amount of padding between each to
/// ensure that each instance is given its requested size and
/// alignment. On success, returns `(k, offs)` where `k` is the
/// layout of the array and `offs` is the distance between the start
/// of each element in the array.
///
/// (That distance between elements is sometimes known as "stride".)
///
/// On arithmetic overflow, returns `LayoutError`.
pub const fn layout_repeat(layout: &Layout, n: usize) -> Result<(Layout, usize), LayoutError> {
	let padded = layout.pad_to_align();
	#[allow(unstable_name_collisions)]
	if let Ok(repeated) = layout_repeat_packed(&padded, n) {
		Ok((repeated, padded.size()))
	} else {
		Err(layout_error())
	}
}

pub const fn layout_padding_needed_for(layout: &Layout, align: Alignment) -> usize {
	let len_rounded_up = layout_size_rounded_up_to_custom_align(layout, align);
	// SAFETY: Cannot overflow because the rounded-up value is never less
	unsafe { len_rounded_up.unchecked_sub(layout.size()) }
}

/// Creates a layout describing the record for `n` instances of
/// `self`, with no padding between each instance.
///
/// Note that, unlike `repeat`, `repeat_packed` does not guarantee
/// that the repeated instances of `self` will be properly
/// aligned, even if a given instance of `self` is properly
/// aligned. In other words, if the layout returned by
/// `repeat_packed` is used to allocate an array, it is not
/// guaranteed that all elements in the array will be properly
/// aligned.
///
/// On arithmetic overflow, returns `LayoutError`.
pub const fn layout_repeat_packed(layout: &Layout, n: usize) -> Result<Layout, LayoutError> {
	if let Some(size) = layout.size().checked_mul(n) {
		if size > max_size_for_align(Alignment::from_layout(layout)) {
			return Err(layout_error());
		}
		// The safe constructor is called here to enforce the isize size limit.
		Ok(unsafe { Layout::from_size_align_unchecked(size, layout.align()) })
	} else {
		Err(layout_error())
	}
}

/// Returns the smallest multiple of `align` greater than or equal to `self.size()`.
///
/// This can return at most `Alignment::MAX` (aka `isize::MAX + 1`)
/// because the original size is at most `isize::MAX`.
#[inline]
const fn layout_size_rounded_up_to_custom_align(layout: &Layout, align: Alignment) -> usize {
	// SAFETY:
	// Rounded up value is:
	//   size_rounded_up = (size + align - 1) & !(align - 1);
	//
	// The arithmetic we do here can never overflow:
	//
	// 1. align is guaranteed to be > 0, so align - 1 is always
	//    valid.
	//
	// 2. size is at most `isize::MAX`, so adding `align - 1` (which is at
	//    most `isize::MAX`) can never overflow a `usize`.
	//
	// 3. masking by the alignment can remove at most `align - 1`,
	//    which is what we just added, thus the value we return is never
	//    less than the original `size`.
	//
	// (Size 0 Align MAX is already aligned, so stays the same, but things like
	// Size 1 Align MAX or Size isize::MAX Align 2 round up to `isize::MAX + 1`.)
	unsafe {
		let align_m1 = align.as_usize().unchecked_sub(1);
		#[allow(clippy::let_and_return)]
		let size_rounded_up = layout.size().unchecked_add(align_m1) & !align_m1;
		size_rounded_up
	}
}

#[inline(always)]
const fn max_size_for_align(align: Alignment) -> usize {
	// (power-of-two implies align != 0.)

	// Rounded up size is:
	//   size_rounded_up = (size + align - 1) & !(align - 1);
	//
	// We know from above that align != 0. If adding (align - 1)
	// does not overflow, then rounding up will be fine.
	//
	// Conversely, &-masking with !(align - 1) will subtract off
	// only low-order-bits. Thus if overflow occurs with the sum,
	// the &-mask cannot subtract enough to undo that overflow.
	//
	// Above implies that checking for summation overflow is both
	// necessary and sufficient.

	// SAFETY: the maximum possible alignment is `isize::MAX + 1`,
	// so the subtraction cannot overflow.
	unsafe { (isize::MAX as usize + 1).unchecked_sub(align.as_usize()) }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MemoryPool {
	Gpu,
	Cpu,

	/// Standard system memory, typically CPU-accessible RAM.
	///
	/// - **Use Case:** General-purpose allocations, application logic, staging buffers.
	/// - **On a PC:** This is the main system RAM.
	/// - **On a Console (UMA):** This is shared RAM configured for optimal CPU cache coherency.
	#[default]
	CpuAccessible,

	/// Memory physically located on the GPU. Fastest for GPU access, but may be slow or
	/// inaccessible for the CPU.
	///
	/// - **Use Case:** Render targets, depth buffers, textures, and buffers used exclusively by the GPU.
	/// - **On a PC:** This is the GPU's VRAM (e.g., GDDR6).
	/// - **On a Console (UMA):** This is shared RAM configured for optimal GPU cache performance.
	GpuLocal,

	/// System RAM that is specially mapped for efficient, one-way transfers *to* the GPU.
	/// The CPU writes to this memory, and the GPU reads from it.
	///
	/// - **Use Case:** Uploading vertex data, textures, or constants to the GPU.
	/// - **On a PC:** Often called the "UPLOAD" or "BAR" heap.
	/// - **On a Console (UMA):** A region of shared RAM with write-combined caching for the CPU.
	CpuToGpu,

	/// System RAM that is specially mapped for efficient, one-way transfers *from* the GPU.
	/// The GPU writes to this memory, and the CPU reads it.
	///
	/// - **Use Case:** Reading back screenshots, GPU profiling data, or results of compute shaders.
	/// - **On a PC:** Often called the "READBACK" heap.
	/// - **On a Console (UMA):** A region of shared RAM with cached properties for the CPU.
	GpuToCpu,
}

pub struct AllocTrackingInfo {
	pub category: u16,
	// -Z location-detail
	pub location: &'static core::panic::Location<'static>,
}

bitflags::bitflags! {
	pub struct VirtalAllocType: u32 {
		const RESERVE = 1 << 0;
		const COMMIT = 1 << 1;
		const RELEASE = 1 << 2;
	}
}

/// An implementation of `Allocator` can allocate, grow, shrink, and deallocate arbitrary blocks of
/// data described via [`Layout`][].
///
/// `Allocator` is designed to be implemented on ZSTs, references, or smart pointers.
/// An allocator for `MyAlloc([u8; N])` cannot be moved, without updating the pointers to the
/// allocated memory.
///
/// In contrast to [`GlobalAlloc`][], `Allocator` allows zero-sized allocations. If an underlying
/// allocator does not support this (like jemalloc) or responds by returning a null pointer
/// (such as `libc::malloc`), this must be caught by the implementation.
///
/// ### Currently allocated memory
///
/// Some of the methods require that a memory block is *currently allocated* by an allocator.
/// This means that:
///  * the starting address for that memory block was previously
///    returned by [`allocate`], [`reallocate`], [`grow`], or [`shrink`], and
///  * the memory block has not subsequently been deallocated.
///
/// A memory block is deallocated by a call to [`deallocate`],
/// or by a call to [`reallocate`] or [`shrink`] that returns `Ok`.
/// A call to [`reallocate`] or [`shrink`] that returns `Err`,
/// does not deallocate the memory block passed to it.
///
/// [`allocate`]: Allocator::allocate
/// [`reallocate`]: Allocator::reallocate
/// [`resize`]: Allocator::resize
/// [`grow`]: Allocator::grow
/// [`shrink`]: Allocator::shrink
/// [`deallocate`]: Allocator::deallocate
///
/// ### Memory fitting
///
/// Some of the methods require that a `layout` *fit* a memory block or vice versa. This means that the
/// following conditions must hold:
///  * the memory block must be *currently allocated* with alignment of [`layout.align()`], and
///  * [`layout.size()`] must fall in the range `min ..= max`, where:
///    - `min` is the size of the layout used to allocate the block, and
///    - `max` is the actual size returned from [`allocate`], [`reallocate`], [`grow`], or [`shrink`].
///
/// [`layout.align()`]: Layout::align
/// [`layout.size()`]: Layout::size
///
/// # Safety
///
/// Memory blocks that are [*currently allocated*] by an allocator,
/// must point to valid memory, and retain their validity while until either:
///  - the memory block is deallocated, or
///  - the allocator is dropped.
///
/// Copying, cloning, or moving the allocator must not invalidate memory blocks returned from it.
/// A copied or cloned allocator must behave like the original allocator.
///
/// A memory block which is [*currently allocated*] may be passed to
/// any method of the allocator that accepts such an argument.
///
/// [*currently allocated*]: #currently-allocated-memory
pub unsafe trait Allocator {
	// type ThreadSafe: Allocator + Send + Sync;

	/// Attempts to allocate a block of memory.
	///
	/// On success, returns a [`NonNull<[u8]>`][NonNull] meeting the size and alignment guarantees of `layout`.
	///
	/// The returned block may have a larger size than specified by `layout.size()`, and may or may
	/// not have its contents initialized.
	///
	/// The returned block of memory remains valid as long as it is [*currently allocated*] and the shorter of:
	///   - the borrow-checker lifetime of the allocator type itself.
	///   - as long as at the allocator and all its clones has not been dropped.
	///
	/// # Errors
	///
	/// Returning `Err` indicates that either memory is exhausted or `layout` does not meet
	/// allocator's size or alignment constraints.
	///
	/// Implementations are encouraged to return `Err` on memory exhaustion rather than panicking or
	/// aborting, but this is not a strict requirement. (Specifically: it is *legal* to implement
	/// this trait atop an underlying native allocation library that aborts on memory exhaustion.)
	///
	/// Clients wishing to abort computation in response to an allocation error are encouraged to
	/// call the [`handle_alloc_error`] function, rather than directly invoking `panic!` or similar.
	///
	/// [`handle_alloc_error`]: alloc::alloc::handle_alloc_error
	fn allocate(&self, layout: core::alloc::Layout) -> Result<NonNull<[u8]>, AllocError>;

	/// Behaves like `allocate`, but also ensures that the returned memory is zero-initialized.
	///
	/// # Errors
	///
	/// Returning `Err` indicates that either memory is exhausted or `layout` does not meet
	/// allocator's size or alignment constraints.
	///
	/// Implementations are encouraged to return `Err` on memory exhaustion rather than panicking or
	/// aborting, but this is not a strict requirement. (Specifically: it is *legal* to implement
	/// this trait atop an underlying native allocation library that aborts on memory exhaustion.)
	///
	/// Clients wishing to abort computation in response to an allocation error are encouraged to
	/// call the [`handle_alloc_error`] function, rather than directly invoking `panic!` or similar.
	///
	/// [`handle_alloc_error`]: alloc::alloc::handle_alloc_error
	#[inline(always)]
	fn allocate_zeroed(&self, layout: core::alloc::Layout) -> Result<NonNull<[u8]>, AllocError> {
		let ptr = self.allocate(layout)?;
		// SAFETY: `alloc` returns a valid memory block
		unsafe { ptr.cast::<u8>().write_bytes(0, ptr.len()) }
		Ok(ptr)
	}

	/// Deallocates the memory referenced by `ptr`.
	///
	/// # Safety
	///
	/// * `ptr` must denote a block of memory [*currently allocated*] via this allocator, and
	/// * `layout` must [*fit*] that block of memory.
	///
	/// [*currently allocated*]: #currently-allocated-memory
	/// [*fit*]: #memory-fitting
	unsafe fn deallocate(&self, ptr: core::ptr::NonNull<u8>, layout: core::alloc::Layout);

	/// Attempts to expand or shrink memory in place.
	///
	/// If this returns `Ok`, the pointer passed is suitable for holding data described by `new_size`. To accomplish
	/// this, the allocator may extend or shrink the allocation referenced by `ptr` to fit the new size.
	///
	/// If this method returns `Err` the contents of the memory block are unaltered.
	///
	/// This method should be overwritten by implementors of [`Allocator`] if they want to provide
	/// custom in-place resizing behavior.
	///
	/// It is used by `grow_in_place`, `grow_zeroed_in_place` and `shrink_in_place`.
	///
	/// # Safety
	///
	/// * `ptr` must denote a block of memory [*currently allocated*] via this allocator.
	/// * `layout` must [*fit*] that block of memory.
	///
	#[inline(always)]
	unsafe fn resize(
		&self,
		ptr: core::ptr::NonNull<u8>,
		layout: core::alloc::Layout,
		new_size: core::num::NonZero<usize>,
	) -> Result<(), AllocError> {
		let _ = (ptr, layout, new_size);
		Err(AllocError)
	}

	/// Behaves like [`Allocator::resize`], but ensures that the additional memory is zero-initialized.
	///
	/// For more information, see [`Allocator::grow`] and [`Allocator::shrink`].
	///
	/// # Safety
	///
	/// * `ptr` must denote a block of memory [*currently allocated*] via this allocator.
	/// * `old_layout` must [*fit*] that block of memory (The `new_layout` argument need not fit it.).
	/// * `new_layout.size()` must be smaller than or equal to `old_layout.size()`.
	///
	/// [*currently allocated*]: #currently-allocated-memory
	/// [*fit*]: #memory-fitting
	#[inline(always)]
	unsafe fn resize_zeroed(
		&self,
		ptr: core::ptr::NonNull<u8>,
		layout: core::alloc::Layout,
		new_size: core::num::NonZero<usize>,
	) -> Result<(), AllocError> {
		unsafe { self.resize(ptr, layout, new_size) }?;

		if new_size.get() > layout.size() {
			unsafe {
				ptr.cast::<u8>()
					.add(layout.size())
					.write_bytes(0, new_size.get() - layout.size());
			}
		}

		Ok(())
	}

	/// A simple wrapper around [`Allocator::resize`] to make growing easier and
	/// more performant by providing compiler hints.
	///
	/// This method **should not / is not meant to** be overridden by implementors of [`Allocator`].
	///
	/// # Safety
	///
	/// * `ptr` must denote a block of memory [*currently allocated*] via this allocator.
	/// * `old_layout` must [*fit*] that block of memory.
	/// * `new_size` must be greater than or equal to `old_layout.size()`.
	///
	/// [*currently allocated*]: #currently-allocated-memory
	/// [*fit*]: #memory-fitting
	#[inline(always)]
	unsafe fn grow_in_place(
		&self,
		ptr: core::ptr::NonNull<u8>,
		layout: core::alloc::Layout,
		new_size: core::num::NonZero<usize>,
	) -> Result<(), AllocError> {
		debug_assert!(
			new_size.get() >= layout.size(),
			"`new_size.get()` must be greater than or equal to `layout.size()`"
		);

		unsafe {
			core::hint::assert_unchecked(new_size.get() >= layout.size());
			self.resize(ptr, layout, new_size)
		}
	}

	/// A simple wrapper around [`Allocator::resize_zeroed`] to make growing easier and
	/// more performant by providing compiler hints.
	///
	/// This method **should not / is not meant to** be overridden by implementors of [`Allocator`].
	///
	/// # Safety
	///
	/// * `ptr` must denote a block of memory [*currently allocated*] via this allocator.
	/// * `old_layout` must [*fit*] that block of memory.
	/// * `new_size` must be greater than or equal to `old_layout.size()`.
	///
	/// [*currently allocated*]: #currently-allocated-memory
	/// [*fit*]: #memory-fitting
	#[inline(always)]
	unsafe fn grow_zeroed_in_place(
		&self,
		ptr: core::ptr::NonNull<u8>,
		layout: core::alloc::Layout,
		new_size: core::num::NonZero<usize>,
	) -> Result<(), AllocError> {
		debug_assert!(
			new_size.get() >= layout.size(),
			"`new_size.get()` must be greater than or equal to `layout.size()`"
		);

		unsafe {
			core::hint::assert_unchecked(new_size.get() >= layout.size());
			self.resize_zeroed(ptr, layout, new_size)
		}
	}

	/// A simple wrapper around [`Allocator::resize`] to make shrinking easier and
	/// more performant by providing compiler hints.
	///
	/// This method **should not / is not meant to** be overridden by implementors of [`Allocator`].
	///
	/// # Safety
	///
	/// * `ptr` must denote a block of memory [*currently allocated*] via this allocator.
	/// * `old_layout` must [*fit*] that block of memory.
	/// * `new_size` must be less than or equal to `old_layout.size()`.
	///
	/// [*currently allocated*]: #currently-allocated-memory
	/// [*fit*]: #memory-fitting
	#[inline(always)]
	unsafe fn shrink_in_place(
		&self,
		ptr: core::ptr::NonNull<u8>,
		layout: core::alloc::Layout,
		new_size: core::num::NonZero<usize>,
	) -> Result<(), AllocError> {
		debug_assert!(
			new_size.get() <= layout.size(),
			"`new_size.get()` must be smaller than or equal to `layout.size()`"
		);

		unsafe {
			core::hint::assert_unchecked(new_size.get() <= layout.size());
			self.resize(ptr, layout, new_size)
		}
	}

	/// Attempts to extend or shrink the memory block.
	///
	/// Returns a new [`NonNull<[u8]>`][NonNull] containing a pointer and the actual size of the allocated
	/// memory. The pointer is suitable for holding data described by `new_layout`. To accomplish
	/// this, the allocator may extend or shrink the allocation referenced by `ptr` to fit the new layout.
	///
	/// If this returns `Ok`, then ownership of the memory block referenced by `ptr` has been
	/// transferred to this allocator. Any access to the old `ptr` is Undefined Behavior, even if the
	/// allocation was grown in-place. The newly returned pointer is the only valid pointer
	/// for accessing this memory now.
	///
	/// If this method returns `Err`, then ownership of the memory block has not been transferred to
	/// this allocator, and the contents of the memory block are unaltered.
	///
	/// # Safety
	///
	/// * `ptr` must denote a block of memory [*currently allocated*] via this allocator.
	/// * `old_layout` must [*fit*] that block of memory (The `new_layout` argument need not fit it.).
	///
	#[inline(always)]
	unsafe fn reallocate(
		&self,
		ptr: core::ptr::NonNull<u8>,
		old_layout: core::alloc::Layout,
		new_layout: core::alloc::Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { reallocate::<false>(self, ptr, old_layout, new_layout) }
	}

	/// Same as [`Allocator::reallocate`], but ensures that the new memory is zero-initialized.
	///
	/// For more information, see [`Allocator::reallocate`].
	///
	/// # Safety
	///
	/// * `ptr` must denote a block of memory [*currently allocated*] via this allocator.
	/// * `old_layout` must [*fit*] that block of memory (The `new_layout` argument need not fit it.).
	///
	/// [*currently allocated*]: #currently-allocated-memory
	/// [*fit*]: #memory-fitting
	#[inline(always)]
	unsafe fn reallocate_zeroed(
		&self,
		ptr: core::ptr::NonNull<u8>,
		old_layout: core::alloc::Layout,
		new_layout: core::alloc::Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { reallocate::<true>(self, ptr, old_layout, new_layout) }
	}

	/// A simple wrapper around [`Allocator::reallocate`] to make growing easier and
	/// more performant by providing compiler hints.
	///
	/// This method **should not / is not meant to** be overridden by implementors of [`Allocator`].
	///
	/// # Safety
	///
	/// * `ptr` must denote a block of memory [*currently allocated*] via this allocator.
	/// * `old_layout` must [*fit*] that block of memory (The `new_layout` argument need not fit it.).
	/// * `new_layout.size()` must be greater than or equal to `old_layout.size()`.
	///
	/// Note that `new_layout.align()` need not be the same as `old_layout.align()`.
	///
	/// [*currently allocated*]: #currently-allocated-memory
	/// [*fit*]: #memory-fitting
	#[inline(always)]
	unsafe fn grow(
		&self,
		ptr: core::ptr::NonNull<u8>,
		old_layout: core::alloc::Layout,
		new_layout: core::alloc::Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		debug_assert!(
			new_layout.size() >= old_layout.size(),
			"`new_layout.size()` must be greater than or equal to `old_layout.size()`"
		);

		unsafe {
			core::hint::assert_unchecked(new_layout.size() >= old_layout.size());
			self.reallocate(ptr, old_layout, new_layout)
		}
	}

	/// A simple wrapper around [`Allocator::reallocate_zeroed`] to make growing easier and
	/// more performant by providing compiler hints.
	///
	/// This method **should not / is not meant to** be overridden by implementors of [`Allocator`].
	///
	/// # Safety
	///
	/// * `ptr` must denote a block of memory [*currently allocated*] via this allocator.
	/// * `old_layout` must [*fit*] that block of memory (The `new_layout` argument need not fit it.).
	/// * `new_layout.size()` must be greater than or equal to `old_layout.size()`.
	///
	/// Note that `new_layout.align()` need not be the same as `old_layout.align()`.
	///
	/// [*currently allocated*]: #currently-allocated-memory
	/// [*fit*]: #memory-fitting
	#[inline(always)]
	unsafe fn grow_zeroed(
		&self,
		ptr: core::ptr::NonNull<u8>,
		old_layout: core::alloc::Layout,
		new_layout: core::alloc::Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		debug_assert!(
			new_layout.size() >= old_layout.size(),
			"`new_layout.size()` must be greater than or equal to `old_layout.size()`"
		);

		unsafe {
			core::hint::assert_unchecked(new_layout.size() >= old_layout.size());
			self.reallocate_zeroed(ptr, old_layout, new_layout)
		}
	}

	/// A simple wrapper around [`Allocator::reallocate`] to make shrinking easier and
	/// more performant by providing compiler hints.
	///
	/// This method **should not / is not meant to** be overridden by implementors of [`Allocator`].
	///
	/// # Safety
	///
	/// * `ptr` must denote a block of memory [*currently allocated*] via this allocator.
	/// * `old_layout` must [*fit*] that block of memory (The `new_layout` argument need not fit it.).
	/// * `new_layout.size()` must be less than or equal to `old_layout.size()`.
	///
	/// Note that `new_layout.align()` need not be the same as `old_layout.align()`.
	///
	/// [*currently allocated*]: #currently-allocated-memory
	/// [*fit*]: #memory-fitting
	#[inline(always)]
	unsafe fn shrink(
		&self,
		ptr: core::ptr::NonNull<u8>,
		old_layout: core::alloc::Layout,
		new_layout: core::alloc::Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		debug_assert!(
			new_layout.size() <= old_layout.size(),
			"`new_layout.size()` must be smaller than or equal to `old_layout.size()`"
		);

		unsafe {
			core::hint::assert_unchecked(new_layout.size() <= old_layout.size());
			self.reallocate(ptr, old_layout, new_layout)
		}
	}

	/// Attempts to allocate a block of memory at a specific virtual address.
	///
	/// On success, returns a [`NonNull<u8>`][NonNull] meeting the size and alignment guarantees of `layout`.
	/// The returned block may have a larger size than specified by `layout.size()`, and all contents are zero-initialized.
	///
	/// # Errors
	///
	/// Returning `Err` indicates that either memory is exhausted, the address is invalid or already in use,
	/// or `layout` does not meet allocator's size or alignment constraints.
	///
	/// # Safety
	///
	/// - If `base_addr` is `Some`, the address must be page-aligned and not currently in use.
	/// - The caller must ensure that the memory range `[base_addr, base_addr + layout.size())` is valid and
	///   not used by other parts of the program.
	/// - The layout must have a non-zero size and a valid alignment.
	/// - The caller is responsible for deallocating the memory using the appropriate method.
	unsafe fn virtual_allocate(
		&self,
		base_addr: Option<NonZero<usize>>,
		layout: core::alloc::Layout,
		ty: VirtalAllocType,
	) -> Result<NonNull<u8>, AllocError> {
		let _ = (base_addr, layout, ty);
		Err(AllocError)
	}

	// fn make_thread_safe(&self)
	// where
	// 	Self: Sized,
	// {
	// 	self
	// }

	// region: Debug

	// fn allocated_bytes(&self) -> usize { 0 }

	// fn free_bytes(&self) -> usize { 0 }

	// fn total_allocated_bytes(&self) -> usize { 0 }

	// fn high_water_mark(&self) -> usize { 0 }

	// fn total_allocs(&self) -> usize { 0 }

	// fn total_reallocs(&self) -> usize { 0 }

	// fn total_frees(&self) -> usize { 0 }

	// fn validate_memory(&self) {}

	// endregion: Debug

	/// Creates a "by reference" adapter for this instance of `Allocator`.
	///
	/// The returned adapter also implements `Allocator` and will simply borrow this.
	#[inline(always)]
	fn by_ref(&self) -> &Self
	where
		Self: Sized,
	{
		self
	}
}

unsafe impl<A> Allocator for &A
where
	A: Allocator + ?Sized,
{
	#[inline(always)]
	fn allocate(&self, layout: core::alloc::Layout) -> Result<NonNull<[u8]>, AllocError> { (**self).allocate(layout) }

	#[inline(always)]
	fn allocate_zeroed(&self, layout: core::alloc::Layout) -> Result<NonNull<[u8]>, AllocError> {
		(**self).allocate_zeroed(layout)
	}

	#[inline(always)]
	unsafe fn deallocate(&self, ptr: core::ptr::NonNull<u8>, layout: core::alloc::Layout) {
		unsafe { (**self).deallocate(ptr, layout) }
	}

	#[inline(always)]
	unsafe fn grow(
		&self,
		ptr: core::ptr::NonNull<u8>,
		old_layout: core::alloc::Layout,
		new_layout: core::alloc::Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { (**self).grow(ptr, old_layout, new_layout) }
	}

	#[inline(always)]
	unsafe fn grow_zeroed(
		&self,
		ptr: core::ptr::NonNull<u8>,
		old_layout: core::alloc::Layout,
		new_layout: core::alloc::Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { (**self).grow_zeroed(ptr, old_layout, new_layout) }
	}

	#[inline(always)]
	unsafe fn shrink(
		&self,
		ptr: core::ptr::NonNull<u8>,
		old_layout: core::alloc::Layout,
		new_layout: core::alloc::Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { (**self).shrink(ptr, old_layout, new_layout) }
	}

	unsafe fn grow_in_place(
		&self,
		ptr: core::ptr::NonNull<u8>,
		layout: core::alloc::Layout,
		new_size: core::num::NonZero<usize>,
	) -> Result<(), AllocError> {
		unsafe { (**self).grow_in_place(ptr, layout, new_size) }
	}

	unsafe fn grow_zeroed_in_place(
		&self,
		ptr: core::ptr::NonNull<u8>,
		layout: core::alloc::Layout,
		new_size: core::num::NonZero<usize>,
	) -> Result<(), AllocError> {
		unsafe { (**self).grow_zeroed_in_place(ptr, layout, new_size) }
	}

	unsafe fn shrink_in_place(
		&self,
		ptr: core::ptr::NonNull<u8>,
		layout: core::alloc::Layout,
		new_size: core::num::NonZero<usize>,
	) -> Result<(), AllocError> {
		unsafe { (**self).shrink_in_place(ptr, layout, new_size) }
	}
}

unsafe impl<A> Allocator for &mut A
where
	A: Allocator + ?Sized,
{
	#[inline(always)]
	fn allocate(&self, layout: core::alloc::Layout) -> Result<NonNull<[u8]>, AllocError> { (**self).allocate(layout) }

	#[inline(always)]
	fn allocate_zeroed(&self, layout: core::alloc::Layout) -> Result<NonNull<[u8]>, AllocError> {
		(**self).allocate_zeroed(layout)
	}

	#[inline(always)]
	unsafe fn deallocate(&self, ptr: core::ptr::NonNull<u8>, layout: core::alloc::Layout) {
		unsafe { (**self).deallocate(ptr, layout) }
	}

	#[inline(always)]
	unsafe fn resize(
		&self,
		ptr: core::ptr::NonNull<u8>,
		layout: core::alloc::Layout,
		new_size: core::num::NonZero<usize>,
	) -> Result<(), AllocError> {
		unsafe { (**self).resize(ptr, layout, new_size) }
	}

	#[inline(always)]
	unsafe fn resize_zeroed(
		&self,
		ptr: core::ptr::NonNull<u8>,
		layout: core::alloc::Layout,
		new_size: core::num::NonZero<usize>,
	) -> Result<(), AllocError> {
		unsafe { (**self).resize_zeroed(ptr, layout, new_size) }
	}

	#[inline(always)]
	unsafe fn grow_in_place(
		&self,
		ptr: core::ptr::NonNull<u8>,
		layout: core::alloc::Layout,
		new_size: core::num::NonZero<usize>,
	) -> Result<(), AllocError> {
		unsafe { (**self).grow_in_place(ptr, layout, new_size) }
	}

	#[inline(always)]
	unsafe fn grow_zeroed_in_place(
		&self,
		ptr: core::ptr::NonNull<u8>,
		layout: core::alloc::Layout,
		new_size: core::num::NonZero<usize>,
	) -> Result<(), AllocError> {
		unsafe { (**self).grow_zeroed_in_place(ptr, layout, new_size) }
	}

	#[inline(always)]
	unsafe fn shrink_in_place(
		&self,
		ptr: core::ptr::NonNull<u8>,
		layout: core::alloc::Layout,
		new_size: core::num::NonZero<usize>,
	) -> Result<(), AllocError> {
		unsafe { (**self).shrink_in_place(ptr, layout, new_size) }
	}

	#[inline(always)]
	unsafe fn reallocate(
		&self,
		ptr: core::ptr::NonNull<u8>,
		old_layout: core::alloc::Layout,
		new_layout: core::alloc::Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { (**self).reallocate(ptr, old_layout, new_layout) }
	}

	#[inline(always)]
	unsafe fn reallocate_zeroed(
		&self,
		ptr: core::ptr::NonNull<u8>,
		old_layout: core::alloc::Layout,
		new_layout: core::alloc::Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { (**self).reallocate_zeroed(ptr, old_layout, new_layout) }
	}

	#[inline(always)]
	unsafe fn grow(
		&self,
		ptr: core::ptr::NonNull<u8>,
		old_layout: core::alloc::Layout,
		new_layout: core::alloc::Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { (**self).grow(ptr, old_layout, new_layout) }
	}

	#[inline(always)]
	unsafe fn grow_zeroed(
		&self,
		ptr: core::ptr::NonNull<u8>,
		old_layout: core::alloc::Layout,
		new_layout: core::alloc::Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { (**self).grow_zeroed(ptr, old_layout, new_layout) }
	}

	#[inline(always)]
	unsafe fn shrink(
		&self,
		ptr: core::ptr::NonNull<u8>,
		old_layout: core::alloc::Layout,
		new_layout: core::alloc::Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { (**self).shrink(ptr, old_layout, new_layout) }
	}

	#[inline(always)]
	unsafe fn virtual_allocate(
		&self,
		base_addr: Option<NonZero<usize>>,
		layout: core::alloc::Layout,
		ty: VirtalAllocType,
	) -> Result<NonNull<u8>, AllocError> {
		unsafe { (**self).virtual_allocate(base_addr, layout, ty) }
	}

	// #[inline(always)]
	// fn allocated_bytes(&self) -> usize { (**self).allocated_bytes() }

	// #[inline(always)]
	// fn free_bytes(&self) -> usize { (**self).free_bytes() }

	// #[inline(always)]
	// fn total_allocated_bytes(&self) -> usize { (**self).total_allocated_bytes() }

	// #[inline(always)]
	// fn high_water_mark(&self) -> usize { (**self).high_water_mark() }

	// #[inline(always)]
	// fn total_allocs(&self) -> usize { (**self).total_allocs() }

	// #[inline(always)]
	// fn total_reallocs(&self) -> usize { (**self).total_reallocs() }

	// #[inline(always)]
	// fn total_frees(&self) -> usize { (**self).total_frees() }

	// #[inline(always)]
	// fn validate_memory(&self) { (**self).validate_memory(); }
}

#[cfg(feature = "alloc")]
unsafe impl<A: Allocator> Allocator for std_alloc::rc::Rc<A> {
	fn allocate(&self, layout: core::alloc::Layout) -> Result<NonNull<[u8]>, AllocError> {
		self.as_ref().allocate(layout)
	}

	fn allocate_zeroed(&self, layout: core::alloc::Layout) -> Result<NonNull<[u8]>, AllocError> {
		self.as_ref().allocate_zeroed(layout)
	}

	unsafe fn deallocate(&self, ptr: core::ptr::NonNull<u8>, layout: core::alloc::Layout) {
		unsafe { self.as_ref().deallocate(ptr, layout) }
	}

	unsafe fn reallocate(
		&self,
		ptr: core::ptr::NonNull<u8>,
		old_layout: core::alloc::Layout,
		new_layout: core::alloc::Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { self.as_ref().reallocate(ptr, old_layout, new_layout) }
	}

	unsafe fn reallocate_zeroed(
		&self,
		ptr: core::ptr::NonNull<u8>,
		old_layout: core::alloc::Layout,
		new_layout: core::alloc::Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { self.as_ref().reallocate_zeroed(ptr, old_layout, new_layout) }
	}

	unsafe fn resize(
		&self,
		ptr: core::ptr::NonNull<u8>,
		layout: core::alloc::Layout,
		new_size: core::num::NonZero<usize>,
	) -> Result<(), AllocError> {
		unsafe { self.as_ref().resize(ptr, layout, new_size) }
	}

	unsafe fn resize_zeroed(
		&self,
		ptr: core::ptr::NonNull<u8>,
		layout: core::alloc::Layout,
		new_size: core::num::NonZero<usize>,
	) -> Result<(), AllocError> {
		unsafe { self.as_ref().resize_zeroed(ptr, layout, new_size) }
	}
}

#[cfg(feature = "alloc")]
unsafe impl<A: Allocator> Allocator for std_alloc::sync::Arc<A> {
	fn allocate(&self, layout: core::alloc::Layout) -> Result<NonNull<[u8]>, AllocError> {
		self.as_ref().allocate(layout)
	}

	fn allocate_zeroed(&self, layout: core::alloc::Layout) -> Result<NonNull<[u8]>, AllocError> {
		self.as_ref().allocate_zeroed(layout)
	}

	unsafe fn deallocate(&self, ptr: core::ptr::NonNull<u8>, layout: core::alloc::Layout) {
		unsafe { self.as_ref().deallocate(ptr, layout) }
	}

	unsafe fn reallocate(
		&self,
		ptr: core::ptr::NonNull<u8>,
		old_layout: core::alloc::Layout,
		new_layout: core::alloc::Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { self.as_ref().reallocate(ptr, old_layout, new_layout) }
	}

	unsafe fn reallocate_zeroed(
		&self,
		ptr: core::ptr::NonNull<u8>,
		old_layout: core::alloc::Layout,
		new_layout: core::alloc::Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { self.as_ref().reallocate_zeroed(ptr, old_layout, new_layout) }
	}

	unsafe fn resize(
		&self,
		ptr: core::ptr::NonNull<u8>,
		layout: core::alloc::Layout,
		new_size: core::num::NonZero<usize>,
	) -> Result<(), AllocError> {
		unsafe { self.as_ref().resize(ptr, layout, new_size) }
	}

	unsafe fn resize_zeroed(
		&self,
		ptr: core::ptr::NonNull<u8>,
		layout: core::alloc::Layout,
		new_size: core::num::NonZero<usize>,
	) -> Result<(), AllocError> {
		unsafe { self.as_ref().resize_zeroed(ptr, layout, new_size) }
	}
}

#[macro_export]
macro_rules! delegate_allocate {
	($($field:ident),*) => { $crate::delegate_allocate! { iter [$($field),*] } };
	(iter $field:ident) => {
		fn allocate(&self, layout: core::alloc::Layout) -> Result<NonNull<[u8]>, AllocError> {
			for alloc in [&$( &self.$field ),*].iter() {
				if let Ok(ptr) = alloc.allocate(layout) {
					return Ok(ptr);
				}
			}

			Err(AllocError)
		}

		fn allocate_zeroed(&self, layout: core::alloc::Layout) -> Result<NonNull<[u8]>, AllocError> {
			for alloc in [&$( &self.$field ),*].iter() {
				if let Ok(ptr) = alloc.allocate_zeroed(layout) {
					return Ok(ptr);
				}
			}

			Err(AllocError)
		}

		unsafe fn deallocate(&self, ptr: core::ptr::NonNull<u8>, layout: core::alloc::Layout) {
			for alloc in [&$( &self.$field ),*].iter() {
				if alloc.owns(ptr, layout) {
					alloc.deallocate(ptr, layout);
					return;
				}
			}

			panic!("Pointer {:p} with layout {:?} was not allocated by this allocator", ptr.as_ptr(), layout);
		}

		unsafe fn resize(
			&self,
			ptr: core::ptr::NonNull<u8>,
			layout: core::alloc::Layout,
			new_size: core::num::NonZero<usize>,
		) -> Result<(), AllocError> {
			for alloc in [&$( &self.$field ),*].iter() {
				if alloc.owns(ptr, layout) {
					return alloc.resize(ptr, layout, new_size);
				}
			}

			Err(AllocError)
		}

		unsafe fn resize_zeroed(
			&self,
			ptr: core::ptr::NonNull<u8>,
			layout: core::alloc::Layout,
			new_size: core::num::NonZero<usize>,
		) -> Result<(), AllocError> {
			for alloc in [&$( &self.$field ),*].iter() {
				if alloc.owns(ptr, layout) {
					return alloc.resize_zeroed(ptr, layout, new_size);
				}
			}

			Err(AllocError)
		}

		unsafe fn reallocate(
			&self,
			ptr: core::ptr::NonNull<u8>,
			old_layout: core::alloc::Layout,
			new_layout: core::alloc::Layout,
		) -> Result<NonNull<[u8]>, AllocError> {
			for alloc in [&$( &self.$field ),*].iter() {
				if alloc.owns(ptr, old_layout) {
					return unsafe { alloc.reallocate(ptr, old_layout, new_layout) };
				}
			}

			Err(AllocError)
		}

		unsafe fn reallocate_zeroed(
			&self,
			ptr: core::ptr::NonNull<u8>,
			old_layout: core::alloc::Layout,
			new_layout: core::alloc::Layout,
		) -> Result<NonNull<[u8]>, AllocError> {
			for alloc in [&$( &self.$field ),*].iter() {
				if alloc.owns(ptr, old_layout) {
					return unsafe { alloc.reallocate_zeroed(ptr, old_layout, new_layout) };
				}
			}

			Err(AllocError)
		}
	};
	(self.$method:ident($($tt:tt),*)) => {
		fn allocate(&self, layout: core::alloc::Layout) -> Result<NonNull<[u8]>, AllocError> {
			self.$method($($tt),*).allocate(layout)
		}

		fn allocate_zeroed(&self, layout: core::alloc::Layout) -> Result<NonNull<[u8]>, AllocError> {
			self.$method($($tt),*).allocate_zeroed(layout)
		}

		unsafe fn deallocate(&self, ptr: core::ptr::NonNull<u8>, layout: core::alloc::Layout) {
			unsafe { self.$method($($tt),*).deallocate(ptr, layout) }
		}

		unsafe fn resize(
			&self,
			ptr: core::ptr::NonNull<u8>,
			layout: core::alloc::Layout,
			new_size: core::num::NonZero<usize>,
		) -> Result<(), AllocError> {
			unsafe { self.$method($($tt),*).resize(ptr, layout, new_size) }
		}

		unsafe fn resize_zeroed(
			&self,
			ptr: core::ptr::NonNull<u8>,
			layout: core::alloc::Layout,
			new_size: core::num::NonZero<usize>,
		) -> Result<(), AllocError> {
			unsafe { self.$method($($tt),*).resize_zeroed(ptr, layout, new_size) }
		}

		unsafe fn reallocate(
			&self,
			ptr: core::ptr::NonNull<u8>,
			old_layout: core::alloc::Layout,
			new_layout: core::alloc::Layout,
		) -> Result<NonNull<[u8]>, AllocError> {
			unsafe { self.$method($($tt),*).reallocate(ptr, old_layout, new_layout) }
		}

		unsafe fn reallocate_zeroed(
			&self,
			ptr: core::ptr::NonNull<u8>,
			old_layout: core::alloc::Layout,
			new_layout: core::alloc::Layout,
		) -> Result<NonNull<[u8]>, AllocError> {
			unsafe { self.$method($($tt),*).reallocate_zeroed(ptr, old_layout, new_layout) }
		}
	};
}

pub trait AllocatorProperties {
	const MINIMUM_ALIGNMENT: Alignment = Alignment::MIN;
	const IS_THREAD_SAFE: bool = false;
}

// unsafe impl<A: Allocator, T: core::ops::Deref<Target = A>> Allocator for T {
// 	fn name(&self) -> &str { self.deref().name() }

// 	fn allocate(&self, layout: core::alloc::Layout) -> Result<NonNull<[u8]>, AllocError> { self.deref().allocate(layout) }

// 	unsafe fn deallocate(&self, ptr: core::ptr::NonNull<u8>, layout: core::alloc::Layout) { self.deref().deallocate(ptr, layout) }
// }

/// A helper function to implement `reallocate` and `reallocate_zeroed`.
/// It first tries to resize the existing allocation in place, and if that fails, it allocates a new block,
/// copies the data, and deallocates the old block.
///
/// If `GROW_ZEROED` is true, the new memory is zero-initialized.
///
/// # Safety
///
/// Same safety requirements as [Allocator::reallocate] and [Allocator::reallocate_zeroed].
#[inline(always)]
pub unsafe fn reallocate<const GROW_ZEROED: bool>(
	alloc: &(impl Allocator + ?Sized),
	ptr: core::ptr::NonNull<u8>,
	old_layout: core::alloc::Layout,
	new_layout: core::alloc::Layout,
) -> Result<NonNull<[u8]>, AllocError> {
	let Some(new_size) = NonZero::new(new_layout.size()) else {
		// If the new size is zero, we can just deallocate the old pointer.
		unsafe { alloc.deallocate(ptr, old_layout) };
		return Ok(NonNull::slice_from_raw_parts(NonNull::dangling(), 0));
	};

	// First try to resize the existing allocation in place
	if old_layout.align() <= new_layout.align() {
		// If the new alignment is less than or equal to the old alignment, we can try in-place resizing.
		let operation = unsafe {
			match GROW_ZEROED {
				true => alloc.resize_zeroed(ptr, old_layout, new_size),
				false => alloc.resize(ptr, old_layout, new_size),
			}
		};

		let Err(_) = operation else { return Ok(NonNull::slice_from_raw_parts(ptr, new_layout.size())) };
	}

	// resize failed, so we need to allocate a new block

	let new_ptr = match GROW_ZEROED {
		true => alloc.allocate_zeroed(new_layout),
		false => alloc.allocate(new_layout),
	}?;

	// SAFETY: because `new_layout.size()` must be greater than or equal to
	// `old_layout.size()`,
	// Both the old and new memory allocation are valid for reads and
	// writes for `old_layout.size()` bytes. Also, because the old allocation wasn't yet
	// deallocated, it cannot overlap `new_ptr`. Thus, the call to `copy_nonoverlapping` is
	// safe. The safety contract for `dealloc` must be upheld by the caller.
	unsafe {
		ptr::copy_nonoverlapping(
			ptr.as_ptr(),
			new_ptr.as_ptr().cast(),
			match old_layout.size() < new_layout.size() {
				// Grow
				true => old_layout.size(),
				// Shrink or same size
				false => new_layout.size(),
			},
		);
		alloc.deallocate(ptr, old_layout);
	}

	Ok(new_ptr)
}
