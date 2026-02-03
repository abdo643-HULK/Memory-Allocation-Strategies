mod unique;

use core::mem::MaybeUninit;

use crate::mem::{self, Alignment};

pub use unique::Unique;

pub use core::ptr::{
	NonNull,
	addr_eq,
	addr_of,
	addr_of_mut,
	copy,
	copy_nonoverlapping,
	dangling,
	dangling_mut,
	drop_in_place,
	eq,
	fn_addr_eq,
	from_mut,
	from_ref,
	hash,
	null,
	null_mut,
	read,
	read_unaligned,
	read_volatile,
	replace,
	slice_from_raw_parts,
	slice_from_raw_parts_mut,
	swap,
	swap_nonoverlapping,
	with_exposed_provenance,
	with_exposed_provenance_mut,
	without_provenance,
	without_provenance_mut,
	write,
	write_bytes,
	write_unaligned,
	write_volatile,
};

#[allow(clippy::wrong_self_convention)]
pub trait PtrExt<T: ?Sized>: Sized {
	/// Returns whether the pointer is aligned to `align`.
	fn is_aligned_to(self, align: Alignment) -> bool;

	#[doc(alias("align_up, align_forward"))]
	fn align_up(self, align: Alignment) -> Option<Self>;

	#[doc(alias("align_down, align_backward"))]
	fn align_down(self, align: Alignment) -> Self;
}

impl<T: ?Sized> PtrExt<T> for *const T {
	#[inline]
	fn is_aligned_to(self, align: Alignment) -> bool { is_aligned_to(self, align) }

	#[inline]
	fn align_up(self, align: Alignment) -> Option<Self> { round_up(self as *mut T, align).map(|p| p.cast_const()) }

	#[inline]
	fn align_down(self, align: Alignment) -> Self { round_down(self as *mut T, align).cast_const() }
}

impl<T: ?Sized> PtrExt<T> for *mut T {
	#[inline]
	fn is_aligned_to(self, align: Alignment) -> bool { is_aligned_to(self, align) }

	#[inline]
	fn align_up(self, align: Alignment) -> Option<Self> { round_up(self, align) }

	#[inline]
	fn align_down(self, align: Alignment) -> Self { round_down(self, align) }
}

#[inline(always)]
#[allow(clippy::not_unsafe_ptr_arg_deref)]
#[doc(alias("align_up, align_forward"))]
pub fn round_up<T: ?Sized>(ptr: *mut T, align: Alignment) -> Option<*mut T> {
	let addr = ptr.addr();
	let aligned = mem::round_up_to(addr, align)?;
	Some(unsafe { ptr.byte_add(aligned - addr) })
}

#[inline(always)]
#[doc(alias("align_down, align_backward"))]
pub fn round_down<T: ?Sized>(ptr: *mut T, alignment: Alignment) -> *mut T {
	ptr.wrapping_byte_sub(ptr.addr() & (alignment.as_usize() - 1))
}

// Odin lang implementation:
// align_forward_uintptr :: #force_inline proc(ptr, align: uintptr) -> uintptr {
// 	assert(is_power_of_two_uintptr(align))
// 	p := ptr
// 	modulo := p & (align-1)
// 	if modulo != 0 {
// 		p += align - modulo
// 	}
// 	return p
// }

/// # Safety
///
/// Same as [`align_up`]
#[inline(always)]
#[doc(alias = "align_backward")]
pub unsafe fn align_down(ptr: NonNull<u8>, align: Alignment) -> Option<NonNull<u8>> {
	let aligned_ptr = ptr.as_ptr().wrapping_sub(ptr.addr().get() & (align.as_usize() - 1));
	NonNull::new(aligned_ptr)
}

/// # Safety
///
/// Same as [`align_up`]
#[inline(always)]
#[doc(alias = "align_down")]
pub unsafe fn align_backward(ptr: NonNull<u8>, align: Alignment) -> Option<NonNull<u8>> {
	unsafe { align_down(ptr, align) }
}

/// Converts a raw pointer to a slice of `MaybeUninit<T>`.
/// # Safety
/// - The caller must ensure that `ptr` is valid for reads of `ptr.len()` elements of type `T`.
/// - The caller must ensure that `ptr` is properly aligned for type `T`.
/// - The caller must ensure that the lifetime `'a` does not outlive the lifetime of the data pointed to by `ptr`.
pub const unsafe fn as_uninit_slice_mut<'a, T>(ptr: *mut [T]) -> Option<&'a mut [MaybeUninit<T>]> {
	match ptr.is_null() {
		true => None,
		false => {
			// SAFETY: the caller must uphold the safety contract for `as_uninit_slice_mut`.
			Some(unsafe { core::slice::from_raw_parts_mut(ptr as *mut MaybeUninit<T>, ptr.len()) })
		},
	}
}

/// Returns whether the pointer is aligned to `align`.
///
/// For non-`Sized` pointees this operation considers only the data pointer,
/// ignoring the metadata.
///
/// # Panics
///
/// The function panics if `align` is not a power-of-two (this includes 0).
///
/// # Examples
///
/// ```
/// // On some platforms, the alignment of i32 is less than 4.
/// #[repr(align(4))]
/// struct AlignedI32(i32);
///
/// let mut data = AlignedI32(42);
/// let ptr = &mut data as *mut AlignedI32;
///
/// assert!(saga_core::ptr::is_aligned_to(ptr, 1.into()));
/// assert!(saga_core::ptr::is_aligned_to(ptr, 2.into()));
/// assert!(saga_core::ptr::is_aligned_to(ptr, 4.into()));
///
/// assert!(saga_core::ptr::is_aligned_to(ptr.wrapping_byte_add(2), 2.into()));
/// assert!(!saga_core::ptr::is_aligned_to(ptr.wrapping_byte_add(2), 4.into()));
///
/// assert_ne!(saga_core::ptr::is_aligned_to(ptr, 8.into()), saga_core::ptr::is_aligned_to(ptr.wrapping_add(1), 8.into()));
/// ```
#[must_use]
#[inline]
pub fn is_aligned_to<T: ?Sized>(ptr: *const T, align: Alignment) -> bool { ptr.addr() & (align.as_usize() - 1) == 0 }

pub fn align_down_offset<T: ?Sized>(ptr: *const T, align: Alignment) -> usize { ptr.addr() & (align.as_usize() - 1) }

pub mod non_null {
	#![allow(unstable_name_collisions)]

	use core::ptr::NonNull;

	use crate::mem::Alignment;

	/// This method requires align to be a power of two, which can be guaranteed by utilizing the Allocator trait
	/// (and its Layout parameter).
	/// This makes it possible to create a bitmask to align the address in a very efficient way.
	/// To understand how it works, let’s go through it step by step, starting on the right side:
	/// - Since align is a power of two, its binary representation has only a single bit set (e.g. 0b000100000).
	///   This means that align - 1 has all the lower bits set (e.g. 0b00011111).
	/// - By creating the bitwise NOT through the ! operator, we get a number that
	///   has all the bits set except for the bits lower than align (e.g. 0b…111111111100000).
	/// - By performing a bitwise AND on an address and !(align - 1), we align the address downwards.
	///   This works by clearing all the bits that are lower than align.
	/// - Since we want to align upwards instead of downwards, we increase the addr by align - 1 before
	///   performing the bitwise AND. This way, already aligned addresses remain the same while non-aligned
	///   addresses are rounded to the next alignment boundary.
	///
	/// # Safety
	/// If any of the following conditions are violated, the result is Undefined Behavior:
	/// - The computed offset must not overflow isize.
	/// - If the computed offset is non-zero, then `ptr` must be derived from a pointer to some [allocation],
	///   and the entire memory range between `ptr` and the result must be in bounds of that allocation.
	///   In particular, this range must not "wrap around" the edge of the address space.
	///
	/// [allocation]: crate::ptr#allocation
	#[inline(always)]
	#[doc(alias = "align_forward")]
	pub unsafe fn align_up<T>(ptr: NonNull<T>, align: Alignment) -> NonNull<T> {
		let addr = ptr.addr().get();
		let aligned = crate::mem::round_up_to(addr, align).unwrap();
		unsafe { ptr.add(aligned - addr) } // or ptr.add(ptr.align_offset(mask))
	}

	/// # Safety
	///
	/// Same as [`align_up`]
	#[inline(always)]
	pub unsafe fn align_forward<T>(ptr: NonNull<T>, align: Alignment) -> NonNull<T> { unsafe { align_up(ptr, align) } }

	#[inline]
	pub fn is_aligned_to<T: ?Sized>(ptr: NonNull<T>, align: Alignment) -> bool {
		super::is_aligned_to(ptr.as_ptr(), align)
	}

	#[allow(clippy::wrong_self_convention)]
	#[allow(unstable_name_collisions)]
	pub trait NonNullExt<T: ?Sized>: Sized {
		/// Returns whether the pointer is aligned to `align`.
		fn is_aligned_to(self, align: Alignment) -> bool;

		fn align_up(self, align: Alignment) -> Option<Self>;

		fn align_down(self, align: Alignment) -> Option<Self>;
	}

	impl<T: ?Sized> NonNullExt<T> for NonNull<T> {
		#[inline]
		fn is_aligned_to(self, align: Alignment) -> bool { crate::ptr::is_aligned_to(self.as_ptr(), align) }

		#[inline]
		fn align_up(self, align: Alignment) -> Option<Self> {
			super::round_up(self.as_ptr(), align).map(|p| unsafe { NonNull::new_unchecked(p) })
		}

		#[inline]
		fn align_down(self, align: Alignment) -> Option<Self> { NonNull::new(super::round_down(self.as_ptr(), align)) }
	}

	pub trait SliceExt<T>: Sized {
		fn contains_slice(self, slice: NonNull<[T]>) -> bool;

		/// Returns whether the slice contains the pointer.
		#[inline]
		fn contains(self, ptr: NonNull<T>) -> bool { self.contains_slice(NonNull::slice_from_raw_parts(ptr, 1)) }
	}

	impl<T> SliceExt<T> for NonNull<[T]> {
		#[inline]
		fn contains_slice(self, slice: NonNull<[T]>) -> bool { contains_slice(self, slice) }
	}

	#[inline]
	pub fn contains_slice<T>(container: NonNull<[T]>, slice: NonNull<[T]>) -> bool {
		let container_start = container.as_ptr().cast::<T>();
		let container_end = unsafe { container_start.add(container.len()) };
		let slice_start = slice.as_ptr().cast::<T>();
		let slice_end = unsafe { slice_start.add(slice.len()) };

		slice_start >= container_start && slice_end <= container_end
	}
}
