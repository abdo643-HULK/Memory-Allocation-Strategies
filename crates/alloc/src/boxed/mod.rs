#![allow(clippy::len_without_is_empty, clippy::partialeq_ne_impl)]
#![cfg_attr(feature = "dispatch_from_dyn", feature(dispatch_from_dyn))]
#![cfg_attr(feature = "coerce_unsized", feature(coerce_unsized))]

mod convert;
mod iter;
mod utils;

use saga_core::{
	alloc::Layout,
	borrow::{Borrow, BorrowMut},
	cmp::Ordering,
	fmt,
	hash::{Hash, Hasher},
	mem::{self, MaybeUninit},
	ops::{Deref, DerefMut},
	pin::Pin,
	ptr::{self, NonNull},
	task::{Context, Poll},
};

use saga_core::{clone::CloneToUninit, mem::Alignment, ptr::Unique};

use crate::{
	AllocError,
	Allocator,
	allocator::Global,
	collections::raw_vec::RawVec,
	slice::AllocSliceExt,
	str::from_boxed_utf8_unchecked,
};

pub struct Box<T: ?Sized, A: Allocator = Global> {
	ptr: Unique<T>,
	alloc: A,
}

// Safety: Box owns both T and A, so sending is safe if
// sending is safe for T and A.
unsafe impl<T: ?Sized + Send, A: Allocator + Send> Send for Box<T, A> {}

// Safety: Box owns both T and A, so sharing is safe if
// sharing is safe for T and A.
unsafe impl<T: ?Sized + Sync, A: Allocator + Sync> Sync for Box<T, A> {}

// region: Constructors

impl<T> Box<T> {
	#[inline(always)]
	#[must_use]
	#[cfg(not(no_global_oom_handling))]
	pub fn new(x: T) -> Self { Self::new_in(x, Global) }

	#[inline(always)]
	#[cfg(not(no_global_oom_handling))]
	pub fn with(f: impl FnOnce() -> T) -> Self { Self::with_in(f, Global) }

	#[inline(always)]
	pub fn try_new(x: T) -> Result<Self, AllocError> { Self::try_new_in(x, Global) }

	#[inline(always)]
	#[must_use]
	#[cfg(not(no_global_oom_handling))]
	pub fn new_uninit() -> Box<MaybeUninit<T>, Global> { Self::new_uninit_in(Global) }

	#[inline(always)]
	pub fn try_new_uninit() -> Result<Box<MaybeUninit<T>, Global>, AllocError> { Self::try_new_uninit_in(Global) }

	#[inline(always)]
	pub fn pin(x: T) -> Pin<Self> { Self::pin_in(x, Global) }
}

impl<T, A: Allocator> Box<T, A> {
	#[inline(always)]
	#[must_use]
	#[cfg(not(no_global_oom_handling))]
	pub fn new_in(x: T, alloc: A) -> Self {
		let mut boxed = Self::new_uninit_in(alloc);
		unsafe {
			boxed.as_mut_ptr().write(x);
			boxed.assume_init()
		}
	}

	pub fn with_in(f: impl FnOnce() -> T, alloc: A) -> Self {
		let mut boxed = Self::new_uninit_in(alloc);
		unsafe {
			boxed.as_mut_ptr().write(f());
			boxed.assume_init()
		}
	}

	#[inline]
	pub fn try_new_in(x: T, alloc: A) -> Result<Self, AllocError> {
		let mut boxed = Self::try_new_uninit_in(alloc)?;
		unsafe {
			boxed.as_mut_ptr().write(x);
			Ok(boxed.assume_init())
		}
	}

	#[must_use]
	#[inline(always)]
	#[cfg(not(no_global_oom_handling))]
	pub fn new_uninit_in(alloc: A) -> Box<MaybeUninit<T>, A> {
		use alloc::alloc::handle_alloc_error;

		let layout = Layout::new::<MaybeUninit<T>>();
		// NOTE: Prefer match over unwrap_or_else since closure sometimes not inlineable.
		// That would make code size bigger.
		match Box::try_new_uninit_in(alloc) {
			Ok(m) => m,
			Err(_) => handle_alloc_error(layout),
		}
	}

	#[inline(always)]
	pub fn try_new_uninit_in(alloc: A) -> Result<Box<MaybeUninit<T>, A>, AllocError> {
		let layout = Layout::new::<MaybeUninit<T>>();
		let ptr = alloc.allocate(layout)?.cast();
		unsafe { Ok(Box::from_raw_in(ptr.as_ptr(), alloc)) }
	}

	#[inline]
	pub fn into_inner(boxed: Self) -> T {
		// `Box::into_raw_with_allocator` returns a pointer that is properly aligned and non-null.
		let (raw, alloc) = Box::into_raw_with_allocator(boxed);
		let value = unsafe { raw.read() };
		// drop the box to deallocate the memory without dropping the value
		unsafe { drop(Box::from_raw_in(raw.cast::<MaybeUninit<T>>(), alloc)) };
		value
	}

	/// Constructs a new `Pin<Box<T, A>>`. If `T` does not implement [`Unpin`], then
	/// `x` will be pinned in memory and unable to be moved.
	///
	/// Constructing and pinning of the `Box` can also be done in two steps: `Box::pin_in(x, alloc)`
	/// does the same as <code>[Box::into_pin]\([Box::new_in]\(x, alloc))</code>. Consider using
	/// [`into_pin`](Box::into_pin) if you already have a `Box<T, A>`, or if you want to
	/// construct a (pinned) `Box` in a different way than with [`Box::new_in`].
	#[cfg(not(no_global_oom_handling))]
	#[must_use]
	#[inline(always)]
	pub fn pin_in(x: T, alloc: A) -> Pin<Self>
	where
		A: 'static,
	{
		Self::into_pin(Self::new_in(x, alloc))
	}
}

// endregion: Constructors

impl<T, A: Allocator> Box<[T], A> {
	#[must_use]
	pub fn new_uninit_slice_in(len: usize, alloc: A) -> Box<[mem::MaybeUninit<T>], A> {
		unsafe { RawVec::with_capacity_in(len, alloc).into_box(len) }
	}

	pub fn try_new_uninit_slice_in(len: usize, alloc: A) -> Result<Box<[mem::MaybeUninit<T>], A>, AllocError> {
		Ok(unsafe { RawVec::try_with_capacity_in(len, alloc).map_err(|_| AllocError)?.into_box(len) })
	}

	#[inline(always)]
	pub const fn len(&self) -> usize { self.ptr.as_non_null_ptr().len() }
}

impl<T, A: Allocator, const N: usize> Box<[T; N], A> {
	#[inline(always)]
	pub fn slice(b: Self) -> Box<[T], A> {
		let (ptr, alloc) = Box::into_raw_with_allocator(b);
		unsafe { Box::from_raw_in(ptr, alloc) }
	}
}

impl<T, A: Allocator> Box<mem::MaybeUninit<T>, A> {
	#[inline(always)]
	pub unsafe fn assume_init(self) -> Box<T, A> {
		let (raw, alloc) = Self::into_raw_with_allocator(self);
		unsafe { Box::<T, A>::from_raw_in(raw.cast(), alloc) }
	}

	pub fn write(mut boxed: Self, value: T) -> Box<T, A> {
		unsafe {
			(*boxed).write(value);
			boxed.assume_init()
		}
	}
}

impl<T, A: Allocator> Box<[mem::MaybeUninit<T>], A> {
	/// Converts to `Box<[T], A>`.
	///
	/// # Safety
	///
	/// As with [`MaybeUninit::assume_init`],
	/// it is up to the caller to guarantee that the values
	/// really are in an initialized state.
	/// Calling this when the content is not yet fully initialized
	/// causes immediate undefined behavior.
	///
	/// [`MaybeUninit::assume_init`]: mem::MaybeUninit::assume_init
	///
	/// # Examples
	///
	/// ```
	/// #![feature(new_uninit)]
	///
	/// let mut values = Box::<[u32]>::new_uninit_slice(3);
	///
	/// let values = unsafe {
	///     // Deferred initialization:
	///     values[0].as_mut_ptr().write(1);
	///     values[1].as_mut_ptr().write(2);
	///     values[2].as_mut_ptr().write(3);
	///
	///     values.assume_init()
	/// };
	///
	/// assert_eq!(*values, [1, 2, 3])
	/// ```
	#[inline(always)]
	pub unsafe fn assume_init(self) -> Box<[T], A> {
		let (raw, alloc) = Box::into_raw_with_allocator(self);
		unsafe { Box::from_raw_in(raw as *mut [T], alloc) }
	}
}

impl<T: ?Sized, A: Allocator> Box<T, A> {
	#[inline]
	#[must_use]
	pub const unsafe fn from_raw_in(raw: *mut T, alloc: A) -> Self {
		Self {
			ptr: unsafe { Unique::new_unchecked(raw) },
			alloc,
		}
	}

	#[inline]
	pub const unsafe fn from_non_null_in(raw: NonNull<T>, alloc: A) -> Self {
		// SAFETY: guaranteed by the caller.
		unsafe { Box::from_raw_in(raw.as_ptr(), alloc) }
	}

	#[inline]
	pub fn leak<'a>(b: Self) -> &'a mut T
	where
		A: 'a,
	{
		unsafe { &mut *Box::into_raw(b) }
	}

	#[inline]
	pub const fn into_pin(boxed: Self) -> Pin<Self>
	where
		A: 'static,
	{
		// It's not possible to move or replace the insides of a `Pin<Box<T>>`
		// when `T: !Unpin`, so it's safe to pin it directly without any
		// additional requirements.
		unsafe { Pin::new_unchecked(boxed) }
	}

	pub fn into_raw(b: Self) -> *mut T { &raw mut *Self::into_raw_with_allocator(b).0 }

	#[inline(always)]
	pub fn into_raw_with_allocator(b: Self) -> (*mut T, A) {
		let mut b = mem::ManuallyDrop::new(b);
		// We carefully get the raw pointer out in a way that Miri's aliasing model understands what
		// is happening: using the primitive "deref" of `Box`. In case `A` is *not* `Global`, we
		// want *no* aliasing requirements here!
		// In case `A` *is* `Global`, this does not quite have the right behavior; `into_raw`
		// works around that.
		let ptr = &raw mut **b;
		let alloc = unsafe { ptr::read(&b.alloc) };
		(ptr, alloc)
	}

	#[inline(always)]
	pub fn into_non_null(b: Self) -> NonNull<T> { unsafe { NonNull::new_unchecked(Self::into_raw(b)) } }

	#[inline(always)]
	pub fn into_non_null_with_allocator(b: Self) -> (NonNull<T>, A) {
		let (ptr, alloc) = Box::into_raw_with_allocator(b);
		// SAFETY: `Box` is guaranteed to be non-null.
		unsafe { (NonNull::new_unchecked(ptr), alloc) }
	}

	#[inline(always)]
	pub fn into_unique(b: Self) -> (Unique<T>, A) {
		let (ptr, alloc) = Box::into_raw_with_allocator(b);
		unsafe { (Unique::from(&mut *ptr), alloc) }
	}

	#[inline(always)]
	pub const fn allocator(b: &Self) -> &A { &b.alloc }

	#[inline(always)]
	pub const fn allocator_mut(b: &mut Self) -> &mut A { &mut b.alloc }

	#[inline(always)]
	pub const fn as_non_null(b: &mut Self) -> NonNull<T> { b.ptr.as_non_null_ptr() }

	#[inline(always)]
	pub const fn as_ptr(b: &Self) -> *const T { b.ptr.as_ptr() }
}

#[macro_export]
macro_rules! call_once {
	($self:ident($($args:ident),*)) => {{
		/// A wrapper that implements `FnMut` by
		/// calling an inner `FnOnce` closure exactly once.
		struct OnceWrapper<F>(Option<F>);

		let ptr = core::ptr::from_mut(&mut *$self);
		core::ptr::read(ptr)($($args),*)
	}};
}

// It is quite crucial that we only allow the `Global` allocator here.
// Handling arbitrary custom allocators (which can affect the `Box` layout heavily!)
// would need a lot of codegen and interpreter adjustments.
#[cfg(feature = "dispatch_from_dyn")]
impl<T: ?Sized + Unsize<U>, U: ?Sized> DispatchFromDyn<Box<U>> for Box<T, Global> {}

#[cfg(feature = "coerce_unsized")]
impl<T: ?Sized + Unsize<U>, U: ?Sized, A: Allocator> CoerceUnsized<Box<U, A>> for Box<T, A> {}

impl<T: ?Sized, A: Allocator> Drop for Box<T, A> {
	fn drop(&mut self) {
		// the T in the Box is dropped by the compiler before the destructor is run
		unsafe {
			let layout = Layout::for_value::<T>(self.as_ref());
			if layout.size() != 0 {
				self.alloc.deallocate(self.ptr.as_non_null_ptr().cast(), layout);
			}
		}
	}
}

impl<T: fmt::Display + ?Sized, A: Allocator> fmt::Display for Box<T, A> {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { fmt::Display::fmt(&**self, f) }
}

impl<T: fmt::Debug + ?Sized, A: Allocator> fmt::Debug for Box<T, A> {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { fmt::Debug::fmt(&**self, f) }
}

impl<T: ?Sized, A: Allocator> fmt::Pointer for Box<T, A> {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		// It's not possible to extract the inner Uniq directly from the Box,
		// instead we cast it to a *const which aliases the Unique
		let ptr: *const T = &**self;
		fmt::Pointer::fmt(&ptr, f)
	}
}

#[cfg(not(no_global_oom_handling))]
impl<T: Clone, A: Allocator + Clone> Clone for Box<T, A> {
	/// Returns a new box with a `clone()` of this box's contents.
	///
	/// # Examples
	///
	/// ```
	/// let x = Box::new(5);
	/// let y = x.clone();
	///
	/// // The value is the same
	/// assert_eq!(x, y);
	///
	/// // But they are unique objects
	/// assert_ne!(&*x as *const i32, &*y as *const i32);
	/// ```
	#[inline]
	fn clone(&self) -> Self {
		// Pre-allocate memory to allow writing the cloned value directly.
		let mut boxed = Self::new_uninit_in(self.alloc.clone());
		unsafe {
			(**self).clone_to_uninit(Box::as_non_null(&mut boxed).cast());
			boxed.assume_init()
		}
	}

	/// Copies `source`'s contents into `self` without creating a new allocation.
	///
	/// # Examples
	///
	/// ```
	/// let x = Box::new(5);
	/// let mut y = Box::new(10);
	/// let yp: *const i32 = &*y;
	///
	/// y.clone_from(&x);
	///
	/// // The value is the same
	/// assert_eq!(x, y);
	///
	/// // And no allocation occurred
	/// assert_eq!(yp, &*y);
	/// ```
	#[inline]
	fn clone_from(&mut self, source: &Self) { (**self).clone_from(&(**source)); }
}

#[cfg(not(no_global_oom_handling))]
impl<T: Clone, A: Allocator + Clone> Clone for Box<[T], A> {
	fn clone(&self) -> Self {
		let alloc = Box::allocator(self).clone();
		// self.to_vec_in(alloc).into_boxed_slice()
		AllocSliceExt::to_vec_in(self.deref(), alloc).into_boxed_slice()
	}

	/// Copies `source`'s contents into `self` without creating a new allocation,
	/// so long as the two are of the same length.
	///
	/// # Examples
	///
	/// ```
	/// let x = Box::new([5, 6, 7]);
	/// let mut y = Box::new([8, 9, 10]);
	/// let yp: *const [i32] = &*y;
	///
	/// y.clone_from(&x);
	///
	/// // The value is the same
	/// assert_eq!(x, y);
	///
	/// // And no allocation occurred
	/// assert_eq!(yp, &*y);
	/// ```
	fn clone_from(&mut self, source: &Self) {
		if self.len() == source.len() {
			self.clone_from_slice(source);
		} else {
			*self = source.clone();
		}
	}
}

#[cfg(not(no_global_oom_handling))]
impl Clone for Box<str> {
	fn clone(&self) -> Self {
		// this makes a copy of the data
		let buf: Box<[u8]> = self.as_bytes().into();
		unsafe { from_boxed_utf8_unchecked(buf) }
	}
}

impl<T: ?Sized + PartialEq, A: Allocator> PartialEq for Box<T, A> {
	#[inline]
	fn eq(&self, other: &Self) -> bool { PartialEq::eq(&**self, &**other) }
	#[inline]
	fn ne(&self, other: &Self) -> bool { PartialEq::ne(&**self, &**other) }
}

impl<T: ?Sized + PartialOrd, A: Allocator> PartialOrd for Box<T, A> {
	#[inline]
	fn partial_cmp(&self, other: &Self) -> Option<Ordering> { PartialOrd::partial_cmp(&**self, &**other) }
	#[inline]
	fn lt(&self, other: &Self) -> bool { PartialOrd::lt(&**self, &**other) }
	#[inline]
	fn le(&self, other: &Self) -> bool { PartialOrd::le(&**self, &**other) }
	#[inline]
	fn ge(&self, other: &Self) -> bool { PartialOrd::ge(&**self, &**other) }
	#[inline]
	fn gt(&self, other: &Self) -> bool { PartialOrd::gt(&**self, &**other) }
}

impl<T: ?Sized + Ord, A: Allocator> Ord for Box<T, A> {
	#[inline]
	fn cmp(&self, other: &Self) -> Ordering { Ord::cmp(&**self, &**other) }
}

impl<T: ?Sized + Eq, A: Allocator> Eq for Box<T, A> {}

impl<T: ?Sized + Hash, A: Allocator> Hash for Box<T, A> {
	fn hash<H: Hasher>(&self, state: &mut H) { (**self).hash(state); }
}

impl<T: ?Sized + Hasher, A: Allocator> Hasher for Box<T, A> {
	fn finish(&self) -> u64 { (**self).finish() }
	fn write(&mut self, bytes: &[u8]) { (**self).write(bytes) }
	fn write_u8(&mut self, i: u8) { (**self).write_u8(i) }
	fn write_u16(&mut self, i: u16) { (**self).write_u16(i) }
	fn write_u32(&mut self, i: u32) { (**self).write_u32(i) }
	fn write_u64(&mut self, i: u64) { (**self).write_u64(i) }
	fn write_u128(&mut self, i: u128) { (**self).write_u128(i) }
	fn write_usize(&mut self, i: usize) { (**self).write_usize(i) }
	fn write_i8(&mut self, i: i8) { (**self).write_i8(i) }
	fn write_i16(&mut self, i: i16) { (**self).write_i16(i) }
	fn write_i32(&mut self, i: i32) { (**self).write_i32(i) }
	fn write_i64(&mut self, i: i64) { (**self).write_i64(i) }
	fn write_i128(&mut self, i: i128) { (**self).write_i128(i) }
	fn write_isize(&mut self, i: isize) { (**self).write_isize(i) }
}

#[cfg(feature = "nightly")]
unsafe impl<T: ?Sized, A: Allocator> DerefPure for Box<T, A> {}

impl<T: ?Sized, A: Allocator> Deref for Box<T, A> {
	type Target = T;

	#[inline(always)]
	fn deref(&self) -> &T { unsafe { self.ptr.as_ref() } }
}

impl<T: ?Sized, A: Allocator> DerefMut for Box<T, A> {
	#[inline(always)]
	fn deref_mut(&mut self) -> &mut T { unsafe { self.ptr.as_mut() } }
}

impl<T: ?Sized, A: Allocator> Borrow<T> for Box<T, A> {
	fn borrow(&self) -> &T { self }
}

impl<T: ?Sized, A: Allocator> BorrowMut<T> for Box<T, A> {
	fn borrow_mut(&mut self) -> &mut T { self }
}

impl<T: ?Sized, A: Allocator> AsRef<T> for Box<T, A> {
	#[inline(always)]
	fn as_ref(&self) -> &T { self }
}

impl<T: ?Sized, A: Allocator> AsMut<T> for Box<T, A> {
	#[inline(always)]
	fn as_mut(&mut self) -> &mut T { self }
}

/* Nota bene
 *
 *  We could have chosen not to add this impl, and instead have written a
 *  function of Pin<Box<T>> to Pin<T>. Such a function would not be sound,
 *  because Box<T> implements Unpin even when T does not, as a result of
 *  this impl.
 *
 *  We chose this API instead of the alternative for a few reasons:
 *      - Logically, it is helpful to understand pinning in regard to the
 *        memory region being pointed to. For this reason none of the
 *        standard library pointer types support projecting through a pin
 *        (Box<T> is the only pointer type in std for which this would be
 *        safe.)
 *      - It is in practice very useful to have Box<T> be unconditionally
 *        Unpin because of trait objects, for which the structural auto
 *        trait functionality does not apply (e.g., Box<dyn Foo> would
 *        otherwise not be Unpin).
 *
 *  Another type with the same semantics as Box but only a conditional
 *  implementation of `Unpin` (where `T: Unpin`) would be valid/safe, and
 *  could have a method to project a Pin<T> from it.
 */
impl<T: ?Sized, A: Allocator> Unpin for Box<T, A> {}

impl<F: ?Sized + Future + Unpin, A: Allocator> Future for Box<F, A> {
	type Output = F::Output;

	fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> { F::poll(Pin::new(&mut *self), cx) }
}

#[cfg(feature = "nightly")]
impl<G: ?Sized + core::ops::Coroutine<R> + Unpin, R, A: Allocator> Coroutine<R> for Box<G, A> {
	type Yield = G::Yield;
	type Return = G::Return;

	fn resume(mut self: Pin<&mut Self>, arg: R) -> core::ops::CoroutineState<Self::Yield, Self::Return> {
		G::resume(Pin::new(&mut *self), arg)
	}
}

#[cfg(feature = "nightly")]
impl<G: ?Sized + core::ops::Coroutine<R>, R, A: Allocator> Coroutine<R> for Pin<Box<G, A>>
where
	A: 'static,
{
	type Yield = G::Yield;
	type Return = G::Return;

	fn resume(mut self: Pin<&mut Self>, arg: R) -> core::ops::CoroutineState<Self::Yield, Self::Return> {
		G::resume((*self).as_mut(), arg)
	}
}

#[cfg(feature = "nightly")]
impl<Args: Tuple, F: FnMut<Args> + ?Sized, A: Allocator> FnMut<Args> for Box<F, A> {
	extern "rust-call" fn call_mut(&mut self, args: Args) -> Self::Output { <F as FnMut<Args>>::call_mut(self, args) }
}

#[cfg(feature = "nightly")]
impl<Args: Tuple, F: Fn<Args> + ?Sized, A: Allocator> Fn<Args> for Box<F, A> {
	extern "rust-call" fn call(&self, args: Args) -> Self::Output { <F as Fn<Args>>::call(self, args) }
}

unsafe impl<T: ?Sized + Allocator, A: Allocator> Allocator for Box<T, A> {
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { self.ptr.as_ref() }.allocate(layout)
	}

	fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { self.ptr.as_ref() }.allocate_zeroed(layout)
	}

	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
		unsafe { self.ptr.as_ref() }.deallocate(ptr, layout)
	}

	unsafe fn grow(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { self.ptr.as_ref() }.grow(ptr, old_layout, new_layout)
	}

	unsafe fn grow_zeroed(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { self.ptr.as_ref() }.grow_zeroed(ptr, old_layout, new_layout)
	}

	unsafe fn shrink(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { self.ptr.as_ref() }.shrink(ptr, old_layout, new_layout)
	}

	unsafe fn grow_in_place(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: core::num::NonZero<usize>,
	) -> Result<(), AllocError> {
		unsafe { self.ptr.as_ref() }.grow_in_place(ptr, layout, new_size)
	}

	unsafe fn grow_zeroed_in_place(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: core::num::NonZero<usize>,
	) -> Result<(), AllocError> {
		unsafe { self.ptr.as_ref() }.grow_zeroed_in_place(ptr, layout, new_size)
	}

	unsafe fn shrink_in_place(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: core::num::NonZero<usize>,
	) -> Result<(), AllocError> {
		unsafe { self.ptr.as_ref() }.shrink_in_place(ptr, layout, new_size)
	}
}

#[cfg(feature = "intrusive-collections")]
unsafe impl<T: ?Sized, A: Allocator + Default> intrusive_collections::PointerOps for Box<T, A> {
	type Value = T;
	type Pointer = Box<T, A>;

	#[inline]
	unsafe fn from_raw(&self, raw: *const T) -> Box<T, A> { Box::from_raw_in(raw as *mut T, A::default()) }

	#[inline]
	fn into_raw(&self, ptr: Box<T, A>) -> *const T { Box::into_raw(ptr) as *const T }
}

#[cfg(feature = "intrusive-collections")]
unsafe impl<T: ?Sized, A: Allocator + Default> intrusive_collections::PointerOps for Pin<Box<T, A>> {
	type Value = T;
	type Pointer = Pin<Box<T, A>>;

	#[inline]
	unsafe fn from_raw(&self, raw: *const T) -> Pin<Box<T, A>> {
		Pin::new_unchecked(Box::from_raw_in(raw as *mut T, A::default()))
	}

	#[inline]
	fn into_raw(&self, ptr: Pin<Box<T, A>>) -> *const T {
		Box::into_raw(unsafe { Pin::into_inner_unchecked(ptr) }) as *const T
	}
}
