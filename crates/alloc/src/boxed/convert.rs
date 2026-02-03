#[cfg(not(no_global_oom_handling))]
use saga_core::fmt;
use saga_core::{any::Any, error::Error, pin::Pin};

#[cfg(not(no_global_oom_handling))]
use crate::borrow::Cow;
#[cfg(not(no_global_oom_handling))]
use crate::collections::Vec;
#[cfg(all(feature = "specialization", no_global_oom_handling))]
use crate::collections::raw_vec::RawVec;
#[cfg(not(no_global_oom_handling))]
use crate::str::from_boxed_utf8_unchecked;
#[cfg(not(no_global_oom_handling))]
use crate::string::String;
use crate::{
	allocator::{Allocator, Global},
	boxed::Box,
	slice::AllocSliceExt,
};

#[cfg(not(no_global_oom_handling))]
impl<T> From<T> for Box<T> {
	/// Converts a `T` into a `Box<T>`
	///
	/// The conversion allocates on the heap and moves `t`
	/// from the stack into it.
	///
	/// # Examples
	///
	/// ```rust
	/// let x = 5;
	/// let boxed = Box::new(5);
	///
	/// assert_eq!(Box::from(x), boxed);
	/// ```
	fn from(t: T) -> Self { Box::new(t) }
}

impl<T: ?Sized, A: Allocator> From<Box<T, A>> for Pin<Box<T, A>>
where
	A: 'static,
{
	/// Converts a `Box<T>` into a `Pin<Box<T>>`. If `T` does not implement [`Unpin`], then
	/// `*boxed` will be pinned in memory and unable to be moved.
	///
	/// This conversion does not allocate on the heap and happens in place.
	///
	/// This is also available via [`Box::into_pin`].
	///
	/// Constructing and pinning a `Box` with <code><Pin<Box\<T>>>::from([Box::new]\(x))</code>
	/// can also be written more concisely using <code>[Box::pin]\(x)</code>.
	/// This `From` implementation is useful if you already have a `Box<T>`, or you are
	/// constructing a (pinned) `Box` in a different way than with [`Box::new`].
	fn from(boxed: Box<T, A>) -> Self { Box::into_pin(boxed) }
}

/// Specialization trait used for `From<&[T]>`.
#[cfg(not(no_global_oom_handling))]
trait BoxFromSlice<T, A: Allocator = Global> {
	fn from_slice_in(slice: &[T], alloc: A) -> Self;
}

#[cfg(not(no_global_oom_handling))]
impl<T: Clone, A: Allocator + Unpin> BoxFromSlice<T, A> for Box<[T], A> {
	#[inline]
	#[cfg(feature = "specialization")]
	default fn from_slice_in(slice: &[T], alloc: A) -> Self {
		<[T] as AllocSliceExt<T>>::to_vec_in(slice, alloc).into_boxed_slice()
	}

	#[inline]
	#[cfg(not(feature = "specialization"))]
	fn from_slice_in(slice: &[T], alloc: A) -> Self {
		<[T] as AllocSliceExt<T>>::to_vec_in(slice, alloc).into_boxed_slice()
	}
}

#[cfg(all(feature = "specialization", not(no_global_oom_handling)))]
impl<T: Copy> BoxFromSlice<T> for Box<[T]> {
	#[inline]
	fn from_slice(slice: &[T]) -> Self {
		let len = slice.len();
		let buf = RawVec::with_capacity(len);
		unsafe {
			core::ptr::copy_nonoverlapping(slice.as_ptr(), buf.ptr(), len);
			buf.into_box(slice.len()).assume_init()
		}
	}
}

#[cfg(not(no_global_oom_handling))]
impl<T: Clone, A: Allocator + Unpin + Default> From<&[T]> for Box<[T], A> {
	/// Converts a `&[T]` into a `Box<[T], A>`
	///
	/// This conversion allocates on the heap
	/// and performs a copy of `slice` and its contents.
	///
	/// # Examples
	/// ```rust
	/// // create a &[u8] which will be used to create a Box<[u8]>
	/// let slice: &[u8] = &[104, 101, 108, 108, 111];
	/// let boxed_slice: Box<[u8]> = Box::from(slice);
	///
	/// println!("{boxed_slice:?}");
	/// ```
	#[inline]
	fn from(slice: &[T]) -> Box<[T], A> { <Self as BoxFromSlice<T, A>>::from_slice_in(slice, A::default()) }
}

#[cfg(not(no_global_oom_handling))]
impl<T: Clone, A: Allocator + Unpin + Default> From<&mut [T]> for Box<[T], A> {
	/// Converts a `&mut [T]` into a `Box<[T]>`
	///
	/// This conversion allocates on the heap
	/// and performs a copy of `slice` and its contents.
	///
	/// # Examples
	/// ```rust
	/// // create a &mut [u8] which will be used to create a Box<[u8]>
	/// let mut array = [104, 101, 108, 108, 111];
	/// let slice: &mut [u8] = &mut array;
	/// let boxed_slice: Box<[u8]> = Box::from(slice);
	///
	/// println!("{boxed_slice:?}");
	/// ```
	#[inline]
	fn from(slice: &mut [T]) -> Box<[T], A> { Self::from(&*slice) }
}

#[cfg(not(no_global_oom_handling))]
impl<T: Clone, A: Allocator + Unpin + Default> From<Cow<'_, [T], A>> for Box<[T], A> {
	/// Converts a `Cow<'_, [T]>` into a `Box<[T]>`
	///
	/// When `cow` is the `Cow::Borrowed` variant, this
	/// conversion allocates on the heap and copies the
	/// underlying slice. Otherwise, it will try to reuse the owned
	/// `Vec`'s allocation.
	#[inline]
	fn from(cow: Cow<'_, [T], A>) -> Box<[T], A> {
		match cow {
			Cow::Borrowed(slice) => Box::from(slice),
			Cow::Owned(slice) => Box::from(slice),
		}
	}
}

#[cfg(not(no_global_oom_handling))]
impl<A: Allocator + Unpin + Default> From<&str> for Box<str, A> {
	/// Converts a `&str` into a `Box<str>`
	///
	/// This conversion allocates on the heap
	/// and performs a copy of `s`.
	///
	/// # Examples
	///
	/// ```rust
	/// let boxed: Box<str> = Box::from("hello");
	/// println!("{boxed}");
	/// ```
	#[inline]
	fn from(s: &str) -> Box<str, A> { unsafe { from_boxed_utf8_unchecked(Box::from(s.as_bytes())) } }
}

#[cfg(not(no_global_oom_handling))]
impl<A: Allocator + Unpin + Default> From<&mut str> for Box<str, A> {
	/// Converts a `&mut str` into a `Box<str>`
	///
	/// This conversion allocates on the heap
	/// and performs a copy of `s`.
	///
	/// # Examples
	///
	/// ```rust
	/// let mut original = String::from("hello");
	/// let original: &mut str = &mut original;
	/// let boxed: Box<str> = Box::from(original);
	/// println!("{boxed}");
	/// ```
	#[inline]
	fn from(s: &mut str) -> Box<str, A> { Self::from(&*s) }
}

#[cfg(not(no_global_oom_handling))]
impl<A: Allocator + Unpin + Default> From<Cow<'_, str, A>> for Box<str, A> {
	/// Converts a `Cow<'_, str>` into a `Box<str>`
	///
	/// When `cow` is the `Cow::Borrowed` variant, this
	/// conversion allocates on the heap and copies the
	/// underlying `str`. Otherwise, it will try to reuse the owned
	/// `String`'s allocation.
	///
	/// # Examples
	///
	/// ```rust
	/// use std::borrow::Cow;
	///
	/// let unboxed = Cow::Borrowed("hello");
	/// let boxed: Box<str> = Box::from(unboxed);
	/// println!("{boxed}");
	/// ```
	///
	/// ```rust
	/// # use std::borrow::Cow;
	/// let unboxed = Cow::Owned("hello".to_string());
	/// let boxed: Box<str> = Box::from(unboxed);
	/// println!("{boxed}");
	/// ```
	#[inline]
	fn from(cow: Cow<'_, str, A>) -> Box<str, A> {
		match cow {
			Cow::Borrowed(s) => Box::from(s),
			Cow::Owned(s) => Box::from(s),
		}
	}
}

impl<A: Allocator> From<Box<str, A>> for Box<[u8], A> {
	/// Converts a `Box<str>` into a `Box<[u8]>`
	///
	/// This conversion does not allocate on the heap and happens in place.
	///
	/// # Examples
	/// ```rust
	/// // create a Box<str> which will be used to create a Box<[u8]>
	/// let boxed: Box<str> = Box::from("hello");
	/// let boxed_str: Box<[u8]> = Box::from(boxed);
	///
	/// // create a &[u8] which will be used to create a Box<[u8]>
	/// let slice: &[u8] = &[104, 101, 108, 108, 111];
	/// let boxed_slice = Box::from(slice);
	///
	/// assert_eq!(boxed_slice, boxed_str);
	/// ```
	#[inline]
	fn from(s: Box<str, A>) -> Self {
		let (raw, alloc) = Box::into_raw_with_allocator(s);
		unsafe { Box::from_raw_in(raw as *mut [u8], alloc) }
	}
}

#[cfg(not(no_global_oom_handling))]
impl<T, const N: usize, A: Allocator + Unpin + Default> From<[T; N]> for Box<[T], A> {
	/// Converts a `[T; N]` into a `Box<[T]>`
	///
	/// This conversion moves the array to newly heap-allocated memory.
	///
	/// # Examples
	///
	/// ```rust
	/// let boxed: Box<[u8]> = Box::from([4, 2]);
	/// println!("{boxed:?}");
	/// ```
	fn from(array: [T; N]) -> Box<[T], A> { crate::cast_dyn!(Box::new_in(array, A::default())) }
}

/// Casts a boxed slice to a boxed array.
///
/// # Safety
///
/// `boxed_slice.len()` must be exactly `N`.
unsafe fn boxed_slice_as_array_unchecked<T, A: Allocator, const N: usize>(boxed_slice: Box<[T], A>) -> Box<[T; N], A> {
	debug_assert_eq!(boxed_slice.len(), N);

	let (ptr, alloc) = Box::into_raw_with_allocator(boxed_slice);
	// SAFETY: Pointer and allocator came from an existing box,
	// and our safety condition requires that the length is exactly `N`
	unsafe { Box::from_raw_in(ptr as *mut [T; N], alloc) }
}

impl<T, const N: usize, A: Allocator + Unpin + Default> TryFrom<Box<[T], A>> for Box<[T; N], A> {
	type Error = Box<[T], A>;

	/// Attempts to convert a `Box<[T]>` into a `Box<[T; N]>`.
	///
	/// The conversion occurs in-place and does not require a
	/// new memory allocation.
	///
	/// # Errors
	///
	/// Returns the old `Box<[T]>` in the `Err` variant if
	/// `boxed_slice.len()` does not equal `N`.
	fn try_from(boxed_slice: Box<[T], A>) -> Result<Self, Self::Error> {
		if boxed_slice.len() == N {
			Ok(unsafe { boxed_slice_as_array_unchecked(boxed_slice) })
		} else {
			Err(boxed_slice)
		}
	}
}

#[cfg(not(no_global_oom_handling))]
impl<T, const N: usize, A: Allocator + Unpin + Default> TryFrom<Vec<T, A>> for Box<[T; N], A> {
	type Error = Vec<T, A>;

	/// Attempts to convert a `Vec<T>` into a `Box<[T; N]>`.
	///
	/// Like [`Vec::into_boxed_slice`], this is in-place if `vec.capacity() == N`,
	/// but will require a reallocation otherwise.
	///
	/// # Errors
	///
	/// Returns the original `Vec<T>` in the `Err` variant if
	/// `boxed_slice.len()` does not equal `N`.
	///
	/// # Examples
	///
	/// This can be used with [`vec!`] to create an array on the heap:
	///
	/// ```
	/// let state: Box<[f32; 100]> = vec![1.0; 100].try_into().unwrap();
	/// assert_eq!(state.len(), 100);
	/// ```
	fn try_from(vec: Vec<T, A>) -> Result<Self, Self::Error> {
		if vec.len() == N {
			let boxed_slice = vec.into_boxed_slice();
			Ok(unsafe { boxed_slice_as_array_unchecked(boxed_slice) })
		} else {
			Err(vec)
		}
	}
}

impl<A: Allocator> Box<dyn Any, A> {
	/// Attempts to downcast the box to a concrete type.
	///
	/// # Examples
	///
	/// ```
	/// use std::any::Any;
	///
	/// fn print_if_string(value: Box<dyn Any>) {
	///     if let Ok(string) = value.downcast::<String>() {
	///         println!("String ({}): {}", string.len(), string);
	///     }
	/// }
	///
	/// let my_string = "Hello World".to_string();
	/// print_if_string(Box::new(my_string));
	/// print_if_string(Box::new(0i8));
	/// ```
	#[inline]
	pub fn downcast<T: Any>(self) -> Result<Box<T, A>, Self> {
		if self.is::<T>() { unsafe { Ok(self.downcast_unchecked::<T>()) } } else { Err(self) }
	}

	/// Downcasts the box to a concrete type.
	///
	/// For a safe alternative see [`downcast`].
	///
	/// # Examples
	///
	/// ```
	/// #![feature(downcast_unchecked)]
	///
	/// use std::any::Any;
	///
	/// let x: Box<dyn Any> = Box::new(1_usize);
	///
	/// unsafe {
	///     assert_eq!(*x.downcast_unchecked::<usize>(), 1);
	/// }
	/// ```
	///
	/// # Safety
	///
	/// The contained value must be of type `T`. Calling this method
	/// with the incorrect type is *undefined behavior*.
	///
	/// [`downcast`]: Self::downcast
	#[inline]
	pub unsafe fn downcast_unchecked<T: Any>(self) -> Box<T, A> {
		debug_assert!(self.is::<T>());
		unsafe {
			let (raw, alloc): (*mut dyn Any, _) = Box::into_raw_with_allocator(self);
			Box::from_raw_in(raw as *mut T, alloc)
		}
	}
}

impl<A: Allocator> Box<dyn Any + Send, A> {
	/// Attempts to downcast the box to a concrete type.
	///
	/// # Examples
	///
	/// ```
	/// use std::any::Any;
	///
	/// fn print_if_string(value: Box<dyn Any + Send>) {
	///     if let Ok(string) = value.downcast::<String>() {
	///         println!("String ({}): {}", string.len(), string);
	///     }
	/// }
	///
	/// let my_string = "Hello World".to_string();
	/// print_if_string(Box::new(my_string));
	/// print_if_string(Box::new(0i8));
	/// ```
	#[inline]
	pub fn downcast<T: Any>(self) -> Result<Box<T, A>, Self> {
		if self.is::<T>() { unsafe { Ok(self.downcast_unchecked::<T>()) } } else { Err(self) }
	}

	/// Downcasts the box to a concrete type.
	///
	/// For a safe alternative see [`downcast`].
	///
	/// # Examples
	///
	/// ```
	/// #![feature(downcast_unchecked)]
	///
	/// use std::any::Any;
	///
	/// let x: Box<dyn Any + Send> = Box::new(1_usize);
	///
	/// unsafe {
	///     assert_eq!(*x.downcast_unchecked::<usize>(), 1);
	/// }
	/// ```
	///
	/// # Safety
	///
	/// The contained value must be of type `T`. Calling this method
	/// with the incorrect type is *undefined behavior*.
	///
	/// [`downcast`]: Self::downcast
	#[inline]
	pub unsafe fn downcast_unchecked<T: Any>(self) -> Box<T, A> {
		debug_assert!(self.is::<T>());
		unsafe {
			let (raw, alloc): (*mut (dyn Any + Send), _) = Box::into_raw_with_allocator(self);
			Box::from_raw_in(raw as *mut T, alloc)
		}
	}
}

impl<A: Allocator> Box<dyn Any + Send + Sync, A> {
	/// Attempts to downcast the box to a concrete type.
	///
	/// # Examples
	///
	/// ```
	/// use std::any::Any;
	///
	/// fn print_if_string(value: Box<dyn Any + Send + Sync>) {
	///     if let Ok(string) = value.downcast::<String>() {
	///         println!("String ({}): {}", string.len(), string);
	///     }
	/// }
	///
	/// let my_string = "Hello World".to_string();
	/// print_if_string(Box::new(my_string));
	/// print_if_string(Box::new(0i8));
	/// ```
	#[inline]
	pub fn downcast<T: Any>(self) -> Result<Box<T, A>, Self> {
		if self.is::<T>() { unsafe { Ok(self.downcast_unchecked::<T>()) } } else { Err(self) }
	}

	/// Downcasts the box to a concrete type.
	///
	/// For a safe alternative see [`downcast`].
	///
	/// # Examples
	///
	/// ```
	/// #![feature(downcast_unchecked)]
	///
	/// use std::any::Any;
	///
	/// let x: Box<dyn Any + Send + Sync> = Box::new(1_usize);
	///
	/// unsafe {
	///     assert_eq!(*x.downcast_unchecked::<usize>(), 1);
	/// }
	/// ```
	///
	/// # Safety
	///
	/// The contained value must be of type `T`. Calling this method
	/// with the incorrect type is *undefined behavior*.
	///
	/// [`downcast`]: Self::downcast
	#[inline]
	pub unsafe fn downcast_unchecked<T: Any>(self) -> Box<T, A> {
		debug_assert!(self.is::<T>());
		unsafe {
			let (raw, alloc): (*mut (dyn Any + Send + Sync), _) = Box::into_raw_with_allocator(self);
			Box::from_raw_in(raw as *mut T, alloc)
		}
	}
}

#[cfg(not(no_global_oom_handling))]
impl<'a, E: Error + 'a, A: Allocator + Unpin + Default> From<E> for Box<dyn Error + 'a, A> {
	/// Converts a type of [`Error`] into a box of dyn [`Error`].
	///
	/// # Examples
	///
	/// ```
	/// use std::error::Error;
	/// use std::fmt;
	/// use std::mem;
	///
	/// #[derive(Debug)]
	/// struct AnError;
	///
	/// impl fmt::Display for AnError {
	///     fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
	///         write!(f, "An error")
	///     }
	/// }
	///
	/// impl Error for AnError {}
	///
	/// let an_error = AnError;
	/// assert!(0 == mem::size_of_val(&an_error));
	/// let a_boxed_error = Box::<dyn Error>::from(an_error);
	/// assert!(mem::size_of::<Box<dyn Error>>() == mem::size_of_val(&a_boxed_error))
	/// ```
	fn from(err: E) -> Box<dyn Error + 'a, A> { crate::cast_dyn!(Box::new_in(err, A::default())) }
}

#[cfg(not(no_global_oom_handling))]
impl<'a, E: Error + Send + Sync + 'a, A: Allocator + Send + Sync + Unpin + Default> From<E>
	for Box<dyn Error + Send + Sync + 'a, A>
{
	/// Converts a type of [`Error`] + [`Send`] + [`Sync`] into a box of
	/// dyn [`Error`] + [`Send`] + [`Sync`].
	///
	/// # Examples
	///
	/// ```
	/// use std::error::Error;
	/// use std::fmt;
	/// use std::mem;
	///
	/// #[derive(Debug)]
	/// struct AnError;
	///
	/// impl fmt::Display for AnError {
	///     fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
	///         write!(f, "An error")
	///     }
	/// }
	///
	/// impl Error for AnError {}
	///
	/// unsafe impl Send for AnError {}
	///
	/// unsafe impl Sync for AnError {}
	///
	/// let an_error = AnError;
	/// assert!(0 == mem::size_of_val(&an_error));
	/// let a_boxed_error = Box::<dyn Error + Send + Sync>::from(an_error);
	/// assert!(
	///     mem::size_of::<Box<dyn Error + Send + Sync>>() == mem::size_of_val(&a_boxed_error))
	/// ```
	fn from(err: E) -> Box<dyn Error + Send + Sync + 'a, A> { crate::cast_dyn!(Box::new_in(err, A::default())) }
}

#[cfg(not(no_global_oom_handling))]
impl<'a, A1: Allocator + Send + Sync + Unpin + Default + 'a, A2: Allocator + Unpin + Default> From<String<A1>>
	for Box<dyn Error + Send + Sync + 'a, A2>
{
	/// Converts a [`String`] into a box of dyn [`Error`] + [`Send`] + [`Sync`].
	///
	/// # Examples
	///
	/// ```
	/// use std::error::Error;
	/// use std::mem;
	///
	/// let a_string_error = "a string error".to_string();
	/// let a_boxed_error = Box::<dyn Error + Send + Sync>::from(a_string_error);
	/// assert!(
	///     mem::size_of::<Box<dyn Error + Send + Sync>>() == mem::size_of_val(&a_boxed_error))
	/// ```
	#[inline]
	fn from(err: String<A1>) -> Box<dyn Error + Send + Sync + 'a, A2> {
		struct StringError<A: Allocator>(String<A>);

		impl<A: Allocator> Error for StringError<A> {
			#[allow(deprecated)]
			fn description(&self) -> &str { &self.0 }
		}

		impl<A: Allocator> fmt::Display for StringError<A> {
			fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { fmt::Display::fmt(&self.0, f) }
		}

		// Purposefully skip printing "StringError(..)"
		impl<A: Allocator> fmt::Debug for StringError<A> {
			fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { fmt::Debug::fmt(&self.0, f) }
		}

		crate::cast_dyn!(Box::new_in(StringError(err), A2::default()))
	}
}

#[cfg(not(no_global_oom_handling))]
impl<'a, A1: Allocator + Send + Sync + Unpin + Default + 'a, A2: Allocator + Unpin + Default> From<String<A1>>
	for Box<dyn Error + 'a, A2>
{
	/// Converts a [`String`] into a box of dyn [`Error`].
	///
	/// # Examples
	///
	/// ```
	/// use std::error::Error;
	/// use std::mem;
	///
	/// let a_string_error = "a string error".to_string();
	/// let a_boxed_error = Box::<dyn Error>::from(a_string_error);
	/// assert!(mem::size_of::<Box<dyn Error>>() == mem::size_of_val(&a_boxed_error))
	/// ```
	fn from(str_err: String<A1>) -> Box<dyn Error + 'a, A2> {
		let err1: Box<dyn Error + Send + Sync, A2> = From::from(str_err);
		let err2: Box<dyn Error, A2> = crate::cast_dyn!(err1);
		err2
	}
}

// #[cfg(not(no_global_oom_handling))]
// impl<'a> From<&str> for Box<dyn Error + 'a> {
// 	/// Converts a [`str`] into a box of dyn [`Error`].
// 	///
// 	/// [`str`]: prim@str
// 	///
// 	/// # Examples
// 	///
// 	/// ```
// 	/// use std::error::Error;
// 	/// use std::mem;
// 	///
// 	/// let a_str_error = "a str error";
// 	/// let a_boxed_error = Box::<dyn Error>::from(a_str_error);
// 	/// assert!(mem::size_of::<Box<dyn Error>>() == mem::size_of_val(&a_boxed_error))
// 	/// ```
// 	fn from(err: &str) -> Box<dyn Error + 'a> { From::from(String::from(err)) }
// }

// #[cfg(not(no_global_oom_handling))]
// impl<'a> From<&str> for Box<dyn Error + Send + Sync + 'a> {
// 	/// Converts a [`str`] into a box of dyn [`Error`] + [`Send`] + [`Sync`].
// 	///
// 	/// [`str`]: prim@str
// 	///
// 	/// # Examples
// 	///
// 	/// ```
// 	/// use std::error::Error;
// 	/// use std::mem;
// 	///
// 	/// let a_str_error = "a str error";
// 	/// let a_boxed_error = Box::<dyn Error + Send + Sync>::from(a_str_error);
// 	/// assert!(
// 	///     mem::size_of::<Box<dyn Error + Send + Sync>>() == mem::size_of_val(&a_boxed_error))
// 	/// ```
// 	#[inline]
// 	fn from(err: &str) -> Box<dyn Error + Send + Sync + 'a> { From::from(String::from(err)) }
// }

#[cfg(not(no_global_oom_handling))]
impl<'a, 'b> From<Cow<'b, str>> for Box<dyn Error + Send + Sync + 'a> {
	/// Converts a [`Cow`] into a box of dyn [`Error`] + [`Send`] + [`Sync`].
	///
	/// # Examples
	///
	/// ```
	/// use std::error::Error;
	/// use std::mem;
	/// use std::borrow::Cow;
	///
	/// let a_cow_str_error = Cow::from("a str error");
	/// let a_boxed_error = Box::<dyn Error + Send + Sync>::from(a_cow_str_error);
	/// assert!(
	///     mem::size_of::<Box<dyn Error + Send + Sync>>() == mem::size_of_val(&a_boxed_error))
	/// ```
	fn from(err: Cow<'b, str>) -> Box<dyn Error + Send + Sync + 'a> { From::from(String::from(err)) }
}

#[cfg(not(no_global_oom_handling))]
impl<'a, 'b> From<Cow<'b, str>> for Box<dyn Error + 'a> {
	/// Converts a [`Cow`] into a box of dyn [`Error`].
	///
	/// # Examples
	///
	/// ```
	/// use std::error::Error;
	/// use std::mem;
	/// use std::borrow::Cow;
	///
	/// let a_cow_str_error = Cow::from("a str error");
	/// let a_boxed_error = Box::<dyn Error>::from(a_cow_str_error);
	/// assert!(mem::size_of::<Box<dyn Error>>() == mem::size_of_val(&a_boxed_error))
	/// ```
	fn from(err: Cow<'b, str>) -> Box<dyn Error + 'a> { From::from(String::from(err)) }
}

pub trait AllocDowncastError {
	fn downcast<T: Error + 'static>(err: Box<Self>) -> Result<Box<T>, Box<Self>>;

	fn downcast_in<T: Error + 'static, A: Allocator>(err: Box<Self, A>) -> Result<Box<T, A>, Box<Self, A>>;
}

impl AllocDowncastError for dyn Error {
	#[inline]
	fn downcast<T: Error + 'static>(err: Box<Self>) -> Result<Box<T>, Box<Self>> {
		if err.is::<T>() {
			// unsafe { Ok(crate::cast_dyn!(err; dyn Error)) }
			let (raw, alloc): (*mut dyn Error, _) = Box::into_raw_with_allocator(err);
			Ok(unsafe { Box::from_raw_in(raw as *mut T, alloc) })
		} else {
			Err(err)
		}
	}

	/// Attempts to downcast the box to a concrete type.
	#[inline]
	fn downcast_in<T: Error + 'static, A: Allocator>(err: Box<Self, A>) -> Result<Box<T, A>, Box<Self, A>> {
		if err.is::<T>() {
			// unsafe { Ok(crate::cast_dyn!(err; dyn Error)) }
			let (raw, alloc): (*mut dyn Error, _) = Box::into_raw_with_allocator(err);
			Ok(unsafe { Box::from_raw_in(raw as *mut T, alloc) })
		} else {
			Err(err)
		}
	}
}

impl AllocDowncastError for dyn Error + Send {
	#[inline]
	fn downcast<T: Error + 'static>(err: Box<Self>) -> Result<Box<T>, Box<Self>> {
		let err: Box<dyn Error> = crate::cast_dyn!(err);
		AllocDowncastError::downcast(err)
			.map_err(|s| unsafe { core::mem::transmute::<Box<dyn Error>, Box<dyn Error + Send>>(s) })
	}

	/// Attempts to downcast the box to a concrete type.
	#[inline]
	fn downcast_in<T: Error + 'static, A: Allocator>(err: Box<Self, A>) -> Result<Box<T, A>, Box<Self, A>> {
		let err: Box<dyn Error, A> = crate::cast_dyn!(err);
		AllocDowncastError::downcast_in(err).map_err(|s| {
			// Reapply the `Send` marker.
			// Convert `Box<dyn Error, A>` to `Box<dyn Error + Send, A>` without transmute.
			let (raw, alloc): (*mut _, _) = Box::into_raw_with_allocator(s);
			unsafe {
				Box::from_raw_in(
					core::mem::transmute::<*mut dyn Error, *mut (dyn Error + Send)>(raw),
					alloc,
				)
			}
		})
	}
}

impl AllocDowncastError for dyn Error + Send + Sync {
	#[inline]
	fn downcast<T: Error + 'static>(err: Box<Self>) -> Result<Box<T>, Box<Self>> {
		let err: Box<dyn Error> = crate::cast_dyn!(err);
		AllocDowncastError::downcast(err)
			.map_err(|s| unsafe { core::mem::transmute::<Box<dyn Error>, Box<dyn Error + Send + Sync>>(s) })
	}

	/// Attempts to downcast the box to a concrete type.
	#[inline]
	fn downcast_in<T: Error + 'static, A: Allocator>(err: Box<Self, A>) -> Result<Box<T, A>, Box<Self, A>> {
		let err: Box<dyn Error, A> = crate::cast_dyn!(err);
		AllocDowncastError::downcast_in(err).map_err(|s| {
			// Reapply the `Send` marker.
			// Convert `Box<dyn Error, A>` to `Box<dyn Error + Send, A>` without transmute.
			let (raw, alloc): (*mut _, _) = Box::into_raw_with_allocator(s);
			unsafe {
				Box::from_raw_in(
					core::mem::transmute::<*mut dyn Error, *mut (dyn Error + Send + Sync)>(raw),
					alloc,
				)
			}
		})
	}
}
