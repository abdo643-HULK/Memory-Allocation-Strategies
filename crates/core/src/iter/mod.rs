pub mod adapters;

pub use core::iter::*;

// https://rust-lang.github.io/generic-associated-types-initiative/explainer/iterable.html
pub trait Iterable {
	// Type of item yielded up; will be a reference into `Self`.
	type Item<'collection>
	where
		Self: 'collection;

	// Type of iterator we return. Will return `Self::Item` elements.
	type Iterator<'collection>: Iterator<Item = Self::Item<'collection>>
	where
		Self: 'collection;

	fn iter<'c>(&'c self) -> Self::Iterator<'c>;
	//           ^^                         ^^
	//
	// Returns a `Self::Iter` derived from `self`.
}

// pub struct Iter<'c, T> {
// 	data: &'c [T],
// }

// impl<'c, T> Iterator for Iter<'c, T> {
// 	type Item = &'c T;

// 	fn next(&mut self) -> Option<Self::Item> {
// 		let (prefix_elem, suffix) = self.data.split_first()?;
// 		self.data = suffix;
// 		Some(prefix_elem)
// 	}
// }

impl<'this, T> Iterable for &'this [T] {
	type Item<'c>
		= &'c T
	where
		T: 'c,
		'this: 'c;

	type Iterator<'c>
		= core::slice::Iter<'c, T>
	where
		T: 'c,
		'this: 'c;

	fn iter<'c>(&'c self) -> Self::Iterator<'c> { <[T]>::iter(self) }
}
