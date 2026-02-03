use super::Allocator;

pub trait CloneIn {
	type Cloned<A: Allocator>;

	/// Returns a copy of the value.
	///
	/// # Examples
	///
	/// ```
	/// # #![allow(noop_method_call)]
	/// let hello = "Hello"; // &str implements Clone
	///
	/// assert_eq!("Hello", hello.clone());
	/// ```
	#[must_use = "cloning is often expensive and is not expected to have side effects"]
	fn clone_in<A: Allocator>(&self, alloc: A) -> Self::Cloned<A>;

	/// Performs copy-assignment from `source`.
	///
	/// `a.clone_from(&b)` is equivalent to `a = b.clone()` in functionality,
	/// but can be overridden to reuse the resources of `a` to avoid unnecessary
	/// allocations.
	#[inline]
	fn clone_from_in<A: Allocator>(dest: &mut <Self as CloneIn>::Cloned<A>, src: &Self, alloc: A)
	where
		Self: Sized,
	{
		*dest = src.clone_in(alloc);
	}
}
