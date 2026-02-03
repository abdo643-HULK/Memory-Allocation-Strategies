//! Extensions for `core::mem::MaybeUninit`.

use core::mem::{MaybeUninit, forget, size_of_val};

use crate::scope_guard;

pub trait MaybeUninitSliceExt<T> {
	fn write_copy_of_slice(&mut self, src: &[T]) -> &mut [T]
	where
		T: Copy;

	fn write_clone_of_slice(&mut self, src: &[T]) -> &mut [T]
	where
		T: Clone;

	/// Returns the contents of this `MaybeUninit` slice as a slice of potentially uninitialized bytes.
	fn as_bytes(&self) -> &[MaybeUninit<u8>];

	/// Returns the contents of this `MaybeUninit` slice as a mutable slice of potentially uninitialized bytes.
	fn as_bytes_mut(&mut self) -> &mut [MaybeUninit<u8>];

	/// Drops the contained values in place.
	/// # Safety
	/// - see [`assume_init_drop`]
	unsafe fn assume_init_drop(&mut self);

	/// Gets a shared reference to the contained value.
	/// # Safety
	/// - see [`assume_init_ref`]
	unsafe fn assume_init_ref(&self) -> &[T];

	/// Gets a mutable (unique) reference to the contained value.
	/// # Safety
	/// - see [`assume_init_mut`]
	unsafe fn assume_init_mut(&mut self) -> &mut [T];
}

impl<T> MaybeUninitSliceExt<T> for [MaybeUninit<T>] {
	fn write_copy_of_slice(&mut self, src: &[T]) -> &mut [T]
	where
		T: Copy,
	{
		write_copy_of_slice(self, src)
	}

	fn write_clone_of_slice(&mut self, src: &[T]) -> &mut [T]
	where
		T: Clone,
	{
		write_clone_of_slice(self, src)
	}

	fn as_bytes(&self) -> &[MaybeUninit<u8>] { as_bytes(self) }

	fn as_bytes_mut(&mut self) -> &mut [MaybeUninit<u8>] { as_bytes_mut(self) }

	#[allow(unsafe_op_in_unsafe_fn)]
	#[inline(always)]
	unsafe fn assume_init_drop(&mut self) { assume_init_drop(self) }

	#[allow(unsafe_op_in_unsafe_fn)]
	#[inline(always)]
	unsafe fn assume_init_ref(&self) -> &[T] { assume_init_ref(self) }

	#[allow(unsafe_op_in_unsafe_fn)]
	#[inline(always)]
	unsafe fn assume_init_mut(&mut self) -> &mut [T] { assume_init_mut(self) }
}
/// Returns the contents of this `MaybeUninit` as a slice of potentially uninitialized bytes.
///
/// Note that even if the contents of a `MaybeUninit` have been initialized, the value may still
/// contain padding bytes which are left uninitialized.
///
/// # Examples
///
/// ```
/// #![feature(maybe_uninit_as_bytes, maybe_uninit_write_slice, maybe_uninit_slice)]
/// use core::mem::MaybeUninit;
///
/// let uninit = [MaybeUninit::new(0x1234u16), MaybeUninit::new(0x5678u16)];
/// let uninit_bytes = uninit.as_bytes();
/// let bytes = unsafe { uninit_bytes.assume_init_ref() };
/// let val1 = u16::from_ne_bytes(bytes[0..2].try_into().unwrap());
/// let val2 = u16::from_ne_bytes(bytes[2..4].try_into().unwrap());
/// assert_eq!(&[val1, val2], &[0x1234u16, 0x5678u16]);
/// ```
pub const fn as_bytes<T>(uninit: &[MaybeUninit<T>]) -> &[MaybeUninit<u8>] {
	// SAFETY: MaybeUninit<u8> is always valid, even for padding bytes
	unsafe { core::slice::from_raw_parts(uninit.as_ptr().cast::<MaybeUninit<u8>>(), size_of_val(uninit)) }
}

/// Returns the contents of this `MaybeUninit` slice as a mutable slice of potentially
/// uninitialized bytes.
///
/// Note that even if the contents of a `MaybeUninit` have been initialized, the value may still
/// contain padding bytes which are left uninitialized.
///
/// # Examples
///
/// ```
/// #![feature(maybe_uninit_as_bytes, maybe_uninit_write_slice, maybe_uninit_slice)]
/// use core::mem::MaybeUninit;
///
/// let mut uninit = [MaybeUninit::<u16>::uninit(), MaybeUninit::<u16>::uninit()];
/// let uninit_bytes = MaybeUninit::slice_as_bytes_mut(&mut uninit);
/// uninit_bytes.write_copy_of_slice(&[0x12, 0x34, 0x56, 0x78]);
/// let vals = unsafe { uninit.assume_init_ref() };
/// if cfg!(target_endian = "little") {
///     assert_eq!(vals, &[0x3412u16, 0x7856u16]);
/// } else {
///     assert_eq!(vals, &[0x1234u16, 0x5678u16]);
/// }
/// ```
pub const fn as_bytes_mut<T>(uninit: &mut [MaybeUninit<T>]) -> &mut [MaybeUninit<u8>] {
	// SAFETY: MaybeUninit<u8> is always valid, even for padding bytes
	unsafe { core::slice::from_raw_parts_mut(uninit.as_mut_ptr().cast::<MaybeUninit<u8>>(), size_of_val(uninit)) }
}

/// Drops the contained values in place.
///
/// # Safety
///
/// It is up to the caller to guarantee that every `MaybeUninit<T>` in the slice
/// really is in an initialized state. Calling this when the content is not yet
/// fully initialized causes undefined behavior.
///
/// On top of that, all additional invariants of the type `T` must be
/// satisfied, as the `Drop` implementation of `T` (or its members) may
/// rely on this. For example, setting a `Vec<T>` to an invalid but
/// non-null address makes it initialized (under the current implementation;
/// this does not constitute a stable guarantee), because the only
/// requirement the compiler knows about it is that the data pointer must be
/// non-null. Dropping such a `Vec<T>` however will cause undefined
/// behaviour.
#[inline(always)]
pub unsafe fn assume_init_drop<T>(uninit: &mut [MaybeUninit<T>]) {
	if !uninit.is_empty() {
		// SAFETY: the caller must guarantee that every element of `self`
		// is initialized and satisfies all invariants of `T`.
		// Dropping the value in place is safe if that is the case.
		unsafe { core::ptr::drop_in_place(uninit as *mut [MaybeUninit<T>] as *mut [T]) }
	}
}

/// Gets a shared reference to the contained value.
///
/// # Safety
///
/// Calling this when the content is not yet fully initialized causes undefined
/// behavior: it is up to the caller to guarantee that every `MaybeUninit<T>` in
/// the slice really is in an initialized state.
#[inline(always)]
pub const unsafe fn assume_init_ref<T>(uninit: &[MaybeUninit<T>]) -> &[T] {
	// SAFETY: casting `slice` to a `*const [T]` is safe since the caller guarantees that
	// `slice` is initialized, and `MaybeUninit` is guaranteed to have the same layout as `T`.
	// The pointer obtained is valid since it refers to memory owned by `slice` which is a
	// reference and thus guaranteed to be valid for reads.
	unsafe { &*(uninit as *const [MaybeUninit<T>] as *const [T]) }
}

/// Gets a mutable (unique) reference to the contained value.
///
/// # Safety
///
/// Calling this when the content is not yet fully initialized causes undefined
/// behavior: it is up to the caller to guarantee that every `MaybeUninit<T>` in the
/// slice really is in an initialized state. For instance, `.assume_init_mut()` cannot
/// be used to initialize a `MaybeUninit` slice.
#[inline(always)]
pub const unsafe fn assume_init_mut<T>(uninit: &mut [MaybeUninit<T>]) -> &mut [T] {
	// SAFETY: similar to safety notes for `slice_get_ref`, but we have a
	// mutable reference which is also guaranteed to be valid for writes.
	unsafe { &mut *(uninit as *mut [MaybeUninit<T>] as *mut [T]) }
}

/// Copies the elements from `src` to `self`,
/// returning a mutable reference to the now initialized contents of `self`.
///
/// If `T` does not implement `Copy`, use [`write_clone_of_slice`] instead.
///
/// This is similar to [`slice::copy_from_slice`].
///
/// # Panics
///
/// This function will panic if the two slices have different lengths.
///
/// # Examples
///
/// ```
/// #![feature(maybe_uninit_write_slice)]
/// use std::mem::MaybeUninit;
///
/// let mut dst = [MaybeUninit::uninit(); 32];
/// let src = [0; 32];
///
/// let init = dst.write_copy_of_slice(&src);
///
/// assert_eq!(init, src);
/// ```
///
/// ```
/// #![feature(maybe_uninit_write_slice)]
///
/// let mut vec = Vec::with_capacity(32);
/// let src = [0; 16];
///
/// vec.spare_capacity_mut()[..src.len()].write_copy_of_slice(&src);
///
/// // SAFETY: we have just copied all the elements of len into the spare capacity
/// // the first src.len() elements of the vec are valid now.
/// unsafe {
///     vec.set_len(src.len());
/// }
///
/// assert_eq!(vec, src);
/// ```
///
/// [`write_clone_of_slice`]: slice::write_clone_of_slice
pub const fn write_copy_of_slice<'a, T>(uninit: &'a mut [MaybeUninit<T>], src: &[T]) -> &'a mut [T]
where
	T: Copy,
{
	// SAFETY: &[T] and &[MaybeUninit<T>] have the same layout
	let uninit_src: &[MaybeUninit<T>] = unsafe { core::mem::transmute(src) };

	uninit.copy_from_slice(uninit_src);

	// SAFETY: Valid elements have just been copied into `self` so it is initialized
	unsafe { assume_init_mut(uninit) }
}

/// Clones the elements from `src` to `self`,
/// returning a mutable reference to the now initialized contents of `self`.
/// Any already initialized elements will not be dropped.
///
/// If `T` implements `Copy`, use [`write_copy_of_slice`] instead.
///
/// This is similar to [`slice::clone_from_slice`] but does not drop existing elements.
///
/// # Panics
///
/// This function will panic if the two slices have different lengths, or if the implementation of `Clone` panics.
///
/// If there is a panic, the already cloned elements will be dropped.
///
/// # Examples
///
/// ```
/// #![feature(maybe_uninit_write_slice)]
/// use std::mem::MaybeUninit;
///
/// let mut dst = [const { MaybeUninit::uninit() }; 5];
/// let src = ["wibbly", "wobbly", "timey", "wimey", "stuff"].map(|s| s.to_string());
///
/// let init = dst.write_clone_of_slice(&src);
///
/// assert_eq!(init, src);
///
/// # // Prevent leaks for Miri
/// # unsafe { std::ptr::drop_in_place(init); }
/// ```
///
/// ```
/// #![feature(maybe_uninit_write_slice)]
///
/// let mut vec = Vec::with_capacity(32);
/// let src = ["rust", "is", "a", "pretty", "cool", "language"].map(|s| s.to_string());
///
/// vec.spare_capacity_mut()[..src.len()].write_clone_of_slice(&src);
///
/// // SAFETY: we have just cloned all the elements of len into the spare capacity
/// // the first src.len() elements of the vec are valid now.
/// unsafe {
///     vec.set_len(src.len());
/// }
///
/// assert_eq!(vec, src);
/// ```
///
/// [`write_copy_of_slice`]: slice::write_copy_of_slice
pub fn write_clone_of_slice<'a, T>(uninit: &'a mut [MaybeUninit<T>], src: &[T]) -> &'a mut [T]
where
	T: Clone,
{
	// unlike copy_from_slice this does not call clone_from_slice on the slice
	// this is because `MaybeUninit<T: Clone>` does not implement Clone.

	assert_eq!(
		uninit.len(),
		src.len(),
		"destination and source slices have different lengths"
	);

	// NOTE: We need to explicitly slice them to the same length
	// for bounds checking to be elided, and the optimizer will
	// generate memcpy for simple cases (for example T = u8).
	let len = uninit.len();
	let src = &src[..len];

	struct Guard<'a, T> {
		slice: &'a mut [MaybeUninit<T>],
		initialized: usize,
	}

	// guard is needed b/c panic might happen during a clone
	let mut guard = scope_guard::guard(
		Guard {
			slice: uninit,
			initialized: 0,
		},
		|guard| {
			// SAFETY: we are dropping only the initialized elements
			unsafe { assume_init_drop(&mut guard.slice[..guard.initialized]) }
		},
	);

	#[allow(clippy::needless_range_loop)]
	for i in 0..len {
		guard.slice[i].write(src[i].clone());
		guard.initialized += 1;
	}

	forget(guard);

	// SAFETY: Valid elements have just been written into `self` so it is initialized
	unsafe { assume_init_mut(uninit) }
}
