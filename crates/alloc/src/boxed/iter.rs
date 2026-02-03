#[cfg(feature = "nightly")]
use saga_core::async_iter::AsyncIterator;
use saga_core::{
	iter::FusedIterator,
	pin::Pin,
	slice,
	task::{Context, Poll},
};

#[cfg(not(no_global_oom_handling))]
use crate::borrow::Cow;
#[cfg(not(no_global_oom_handling))]
use crate::string::String;
#[cfg(not(no_global_oom_handling))]
use crate::vec::Vec;
use crate::{Allocator, boxed::Box, vec};

impl<I: Iterator + ?Sized, A: Allocator> Iterator for Box<I, A> {
	type Item = I::Item;

	fn next(&mut self) -> Option<I::Item> { (**self).next() }
	fn size_hint(&self) -> (usize, Option<usize>) { (**self).size_hint() }
	fn nth(&mut self, n: usize) -> Option<I::Item> { (**self).nth(n) }
	fn last(self) -> Option<I::Item> { BoxIter::last(self) }
}

trait BoxIter {
	type Item;
	fn last(self) -> Option<Self::Item>;
}

impl<I: Iterator + ?Sized, A: Allocator> BoxIter for Box<I, A> {
	type Item = I::Item;

	#[cfg(feature = "specialization")]
	default fn last(self) -> Option<I::Item> {
		#[inline]
		fn some<T>(_: Option<T>, x: T) -> Option<T> { Some(x) }

		self.fold(None, some)
	}

	#[cfg(not(feature = "specialization"))]
	fn last(self) -> Option<I::Item> {
		self.fold(
			None,
			#[inline]
			|_, x| Some(x),
		)
	}
}

/// Specialization for sized `I`s that uses `I`s implementation of `last()`
/// instead of the default.
#[cfg(feature = "specialization")]
impl<I: Iterator, A: Allocator> BoxIter for Box<I, A> {
	fn last(self) -> Option<I::Item> { (*self).last() }
}

impl<I: DoubleEndedIterator + ?Sized, A: Allocator> DoubleEndedIterator for Box<I, A> {
	fn next_back(&mut self) -> Option<I::Item> { (**self).next_back() }
	fn nth_back(&mut self, n: usize) -> Option<I::Item> { (**self).nth_back(n) }
}

impl<I: ExactSizeIterator + ?Sized, A: Allocator> ExactSizeIterator for Box<I, A> {
	fn len(&self) -> usize { (**self).len() }

	#[cfg(feature = "nightly")]
	fn is_empty(&self) -> bool { (**self).is_empty() }
}

impl<I: FusedIterator + ?Sized, A: Allocator> FusedIterator for Box<I, A> {}

#[cfg(feature = "nightly")]
impl<S: ?Sized + AsyncIterator + Unpin> AsyncIterator for Box<S> {
	type Item = S::Item;

	fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
		Pin::new(&mut **self).poll_next(cx)
	}

	fn size_hint(&self) -> (usize, Option<usize>) { (**self).size_hint() }
}

/// This implementation is required to make sure that the `Box<[I]>: IntoIterator`
/// implementation doesn't overlap with `IntoIterator for T where T: Iterator` blanket.
#[cfg(feature = "nightly")]
impl<I, A: Allocator> !Iterator for Box<[I], A> {}

/// This implementation is required to make sure that the `&Box<[I]>: IntoIterator`
/// implementation doesn't overlap with `IntoIterator for T where T: Iterator` blanket.
#[cfg(feature = "nightly")]
impl<'a, I, A: Allocator> !Iterator for &'a Box<[I], A> {}

/// This implementation is required to make sure that the `&mut Box<[I]>: IntoIterator`
/// implementation doesn't overlap with `IntoIterator for T where T: Iterator` blanket.
#[cfg(feature = "nightly")]
impl<'a, I, A: Allocator> !Iterator for &'a mut Box<[I], A> {}

// Note: the `#[rustc_skip_during_method_dispatch(boxed_slice)]` on `trait IntoIterator`
// hides this implementation from explicit `.into_iter()` calls on editions < 2024,
// so those calls will still resolve to the slice implementation, by reference.
#[cfg(feature = "nightly")]
impl<I, A: Allocator> IntoIterator for Box<[I], A> {
	type IntoIter = vec::IntoIter<I, A>;
	type Item = I;

	fn into_iter(self) -> vec::IntoIter<I, A> { self.into_vec().into_iter() }
}

impl<'a, I, A: Allocator> IntoIterator for &'a Box<[I], A> {
	type IntoIter = slice::Iter<'a, I>;
	type Item = &'a I;

	fn into_iter(self) -> slice::Iter<'a, I> { self.iter() }
}

#[cfg(feature = "nightly")]
impl<'a, I, A: Allocator> IntoIterator for &'a mut Box<[I], A> {
	type IntoIter = slice::IterMut<'a, I>;
	type Item = &'a mut I;

	fn into_iter(self) -> slice::IterMut<'a, I> { self.iter_mut() }
}

#[cfg(not(no_global_oom_handling))]
impl<I> FromIterator<I> for Box<[I]> {
	fn from_iter<T: IntoIterator<Item = I>>(iter: T) -> Self { iter.into_iter().collect::<Vec<_>>().into_boxed_slice() }
}

#[cfg(not(no_global_oom_handling))]
impl FromIterator<char> for Box<str> {
	fn from_iter<T: IntoIterator<Item = char>>(iter: T) -> Self { String::from_iter(iter).into_boxed_str() }
}

#[cfg(not(no_global_oom_handling))]
impl<'a> FromIterator<&'a char> for Box<str> {
	fn from_iter<T: IntoIterator<Item = &'a char>>(iter: T) -> Self { String::from_iter(iter).into_boxed_str() }
}

#[cfg(not(no_global_oom_handling))]
impl<'a> FromIterator<&'a str> for Box<str> {
	fn from_iter<T: IntoIterator<Item = &'a str>>(iter: T) -> Self { String::from_iter(iter).into_boxed_str() }
}

#[cfg(not(no_global_oom_handling))]
impl<A: Allocator + Default> FromIterator<String<A>> for Box<str, A> {
	fn from_iter<T: IntoIterator<Item = String<A>>>(iter: T) -> Self { String::from_iter(iter).into_boxed_str() }
}

#[cfg(not(no_global_oom_handling))]
impl<A: Allocator + Default> FromIterator<Box<str, A>> for Box<str, A> {
	fn from_iter<T: IntoIterator<Item = Box<str, A>>>(iter: T) -> Self { String::from_iter(iter).into_boxed_str() }
}

#[cfg(not(no_global_oom_handling))]
impl<'a, A: Allocator + Default> FromIterator<Cow<'a, str, A>> for Box<str, A> {
	fn from_iter<T: IntoIterator<Item = Cow<'a, str, A>>>(iter: T) -> Self { String::from_iter(iter).into_boxed_str() }
}
