use core::{
	mem::MaybeUninit,
	ptr::{self, NonNull},
};

pub use core::clone::*;

/// A generalization of [`Clone`] to dynamically-sized types stored in arbitrary containers.
///
/// This trait is implemented for all types implementing [`Clone`], and also [slices](slice) of all
/// such types. You may also implement this trait to enable cloning trait objects and custom DSTs
/// (structures containing dynamically-sized fields).
///
/// # Safety
///
/// Implementations must ensure that when `.clone_to_uninit(dst)` returns normally rather than
/// panicking, it always leaves `*dst` initialized as a valid value of type `Self`.
///
/// # See also
///
/// * [`Clone::clone_from`] is a safe function which may be used instead when `Self` is a [`Sized`]
///   and the destination is already initialized; it may be able to reuse allocations owned by
///   the destination.
/// * [`ToOwned`], which allocates a new destination container.
///
/// [`ToOwned`]: saga_core::borrow::ToOwned
pub unsafe trait CloneToUninit {
	/// Performs copy-assignment from `self` to `dst`.
	///
	/// This is analogous to `core::ptr::write(dst.cast(), self.clone())`,
	/// except that `self` may be a dynamically-sized type ([`!Sized`](Sized)).
	///
	/// Before this function is called, `dst` may point to uninitialized memory.
	/// After this function is called, `dst` will point to initialized memory; it will be
	/// sound to create a `&Self` reference from the pointer with the [pointer metadata]
	/// from `self`.
	///
	/// # Safety
	///
	/// Behavior is undefined if any of the following conditions are violated:
	///
	/// * `dst` must be [valid] for writes for `core::mem::size_of_val(self)` bytes.
	/// * `dst` must be properly aligned to `core::mem::align_of_val(self)`.
	///
	/// [valid]: core::ptr#safety
	/// [pointer metadata]: core::ptr::metadata()
	///
	/// # Panics
	///
	/// This function may panic. (For example, it might panic if memory allocation for a clone
	/// of a value owned by `self` fails.)
	/// If the call panics, then `*dst` should be treated as uninitialized memory; it must not be
	/// read or dropped, because even if it was previously valid, it may have been partially
	/// overwritten.
	///
	/// The caller may also need to take care to deallocate the allocation pointed to by `dst`,
	/// if applicable, to avoid a memory leak, and may need to take other precautions to ensure
	/// soundness in the presence of unwinding.
	///
	/// Implementors should avoid leaking values by, upon unwinding, dropping all component values
	/// that might have already been created. (For example, if a `[Foo]` of length 3 is being
	/// cloned, and the second of the three calls to `Foo::clone()` unwinds, then the first `Foo`
	/// cloned should be dropped.)
	unsafe fn clone_to_uninit(&self, dst: NonNull<u8>);
}

unsafe impl<T: Clone> CloneToUninit for T {
	#[inline]
	unsafe fn clone_to_uninit(&self, dst: NonNull<u8>) {
		// SAFETY: we're calling a specialization with the same contract
		// unsafe { <T as self::uninit::CopySpec>::clone_one(self, dst.cast::<T>()) }
		unsafe {
			// We hope the optimizer will figure out to create the cloned value in-place,
			// skipping ever storing it on the stack and the copy to the destination.
			dst.cast::<T>().write(self.clone());
		}
	}
}

unsafe impl<T: Clone> CloneToUninit for [T] {
	#[inline]
	#[cfg_attr(debug_assertions, track_caller)]
	unsafe fn clone_to_uninit(&self, dst: NonNull<u8>) {
		let mut dst = NonNull::slice_from_raw_parts(dst.cast::<MaybeUninit<T>>(), self.len());
		let uninit_ref = unsafe { dst.as_mut() };

		// Copy the elements
		let mut initializing = InitializingSlice::from_fully_uninit(uninit_ref);
		for element_ref in self {
			// If the clone() panics, `initializing` will take care of the cleanup.
			initializing.push(element_ref.clone());
		}
		// If we reach here, then the entire slice is initialized, and we've satisfied our
		// responsibilities to the caller. Disarm the cleanup guard by forgetting it.
		core::mem::forget(initializing);
	}
}

unsafe impl CloneToUninit for str {
	#[inline]
	#[cfg_attr(debug_assertions, track_caller)]
	unsafe fn clone_to_uninit(&self, dst: NonNull<u8>) {
		// SAFETY: str is just a [u8] with UTF-8 invariant
		unsafe { self.as_bytes().clone_to_uninit(dst) }
	}
}

unsafe impl CloneToUninit for core::ffi::CStr {
	#[cfg_attr(debug_assertions, track_caller)]
	unsafe fn clone_to_uninit(&self, dst: NonNull<u8>) {
		// SAFETY: For now, CStr is just a #[repr(trasnsparent)] [c_char] with some invariants.
		// And we can cast [c_char] to [u8] on all supported platforms (see: to_bytes_with_nul).
		// The pointer metadata properly preserves the length (so NUL is also copied).
		// See: `cstr_metadata_is_length_with_nul` in tests.
		unsafe { self.to_bytes_with_nul().clone_to_uninit(dst) }
	}
}

/// Ownership of a collection of values stored in a non-owned `[MaybeUninit<T>]`, some of which
/// are not yet initialized. This is sort of like a `Vec` that doesn't own its allocation.
/// Its responsibility is to provide cleanup on unwind by dropping the values that *are*
/// initialized, unless disarmed by forgetting.
///
/// This is a helper for `impl<T: Clone> CloneToUninit for [T]`.
struct InitializingSlice<'a, T> {
	data: &'a mut [MaybeUninit<T>],
	/// Number of elements of `*self.data` that are initialized.
	initialized_len: usize,
}

impl<'a, T> InitializingSlice<'a, T> {
	#[inline]
	fn from_fully_uninit(data: &'a mut [MaybeUninit<T>]) -> Self {
		Self {
			data,
			initialized_len: 0,
		}
	}

	/// Push a value onto the end of the initialized part of the slice.
	///
	/// # Panics
	///
	/// Panics if the slice is already fully initialized.
	#[inline]
	fn push(&mut self, value: T) {
		MaybeUninit::write(&mut self.data[self.initialized_len], value);
		self.initialized_len += 1;
	}
}

impl<'a, T> Drop for InitializingSlice<'a, T> {
	#[cold] // will only be invoked on unwind
	fn drop(&mut self) {
		let initialized_slice = ptr::slice_from_raw_parts_mut(self.data.as_mut_ptr().cast(), self.initialized_len);
		// SAFETY:
		// * the pointer is valid because it was made from a mutable reference
		// * `initialized_len` counts the initialized elements as an invariant of this type,
		//   so each of the pointed-to elements is initialized and may be dropped.
		unsafe {
			ptr::drop_in_place::<[T]>(initialized_slice);
		}
	}
}

/// Trait for objects whose [`Clone`] impl is lightweight (e.g. reference-counted)
///
/// Cloning an object implementing this trait should in general:
/// - be O(1) (constant) time regardless of the amount of data managed by the object,
/// - not require a memory allocation,
/// - not require copying more than roughly 64 bytes (a typical cache line size),
/// - not block the current thread,
/// - not have any semantic side effects (e.g. allocating a file descriptor), and
/// - not have overhead larger than a couple of atomic operations.
///
/// The `UseCloned` trait does not provide a method; instead, it indicates that
/// `Clone::clone` is lightweight, and allows the use of the `.use` syntax.
///
/// ## .use postfix syntax
///
/// Values can be `.use`d by adding `.use` postfix to the value you want to use.
///
/// ```ignore (this won't work until we land use)
/// fn foo(f: Foo) {
///     // if `Foo` implements `Copy` f would be copied into x.
///     // if `Foo` implements `UseCloned` f would be cloned into x.
///     // otherwise f would be moved into x.
///     let x = f.use;
///     // ...
/// }
/// ```
///
/// ## use closures
///
/// Use closures allow captured values to be automatically used.
/// This is similar to have a closure that you would call `.use` over each captured value.
pub trait UseCloned: Clone {
	// Empty.
}

macro_rules! impl_use_cloned {
    ($($t:ty)*) => {
        $(
            impl UseCloned for $t {}
        )*
    }
}

impl_use_cloned! {
	usize u8 u16 u32 u64 u128
	isize i8 i16 i32 i64 i128
	f32 f64
	bool char
}
