// use core::iter::FromIterator;

/// A trait for types that support being constructed from an iterator, parameterized by an allocator.
pub trait FromIteratorIn<T> {
	/// The allocator type
	type Alloc;

	/// Similar to [`FromIterator::from_iter`][from_iter], but with a given allocator.
	///
	/// [from_iter]: https://doc.rust-lang.org/std/iter/trait.FromIterator.html#tymethod.from_iter
	///
	/// ```
	/// # use crate::iter::FromIteratorIn;
	/// # use saga_alloc::collections::Vec;
	/// # use bumpalo::Bump;
	/// #
	/// let five_fives = core::iter::repeat(5).take(5);
	/// let bump = Bump::new();
	///
	/// let v = Vec::from_iter_in(five_fives, &bump);
	///
	/// assert_eq!(v, [5, 5, 5, 5, 5]);
	/// ```
	fn from_iter_in<I: IntoIterator<Item = T>>(iter: I, alloc: Self::Alloc) -> Self;
}

/// Extension trait for iterators, in order to allow allocator-parameterized collections to be constructed more easily.
pub trait CollectIn: Iterator + Sized {
	/// Collect all items from an iterator, into a collection parameterized by an allocator.
	/// Similar to [`Iterator::collect`][collect].
	///
	/// [collect]: https://doc.rust-lang.org/std/iter/trait.Iterator.html#method.collect
	///
	/// ```
	/// # use crate::iter::{FromIteratorIn, CollectIn};
	/// # use saga_alloc::collections::{Vec, String};
	/// # use bumpalo::Bump;
	/// #
	/// let bump = Bump::new();
	///
	/// let str = "hello, world!".to_owned();
	/// let bump_str: String<_> = str.chars().collect_in(&bump);
	/// assert_eq!(&bump_str, &str);
	///
	/// let nums: Vec<i32, _> = (0..=3).collect_in::<Vec<_, _>>(&bump);
	/// assert_eq!(&nums, &[0,1,2,3]);
	/// ```
	fn collect_in<C: FromIteratorIn<Self::Item>>(self, alloc: C::Alloc) -> C { C::from_iter_in(self, alloc) }
}

impl<I: Iterator> CollectIn for I {}
