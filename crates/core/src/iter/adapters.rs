#[cfg(feature = "nightly")]
use core::{num::NonZero, ops::Try};

/// Like `Iterator::by_ref`, but requiring `Sized` so it can forward generics.
///
/// Ideally this will no longer be required, eventually, but as can be seen in
/// the benchmarks (as of Feb 2022 at least) `by_ref` can have performance cost.
#[derive(Debug)]
pub struct ByRefSized<'a, I>(pub &'a mut I);

// The following implementations use UFCS-style, rather than trusting autoderef,
// to avoid accidentally calling the `&mut Iterator` implementations.

impl<I: Iterator> Iterator for ByRefSized<'_, I> {
	type Item = I::Item;

	#[inline]
	fn next(&mut self) -> Option<Self::Item> { I::next(self.0) }

	#[inline]
	fn size_hint(&self) -> (usize, Option<usize>) { I::size_hint(self.0) }

	#[cfg(feature = "nightly")]
	#[inline]
	fn advance_by(&mut self, n: usize) -> Result<(), NonZero<usize>> { I::advance_by(self.0, n) }

	#[inline]
	fn nth(&mut self, n: usize) -> Option<Self::Item> { I::nth(self.0, n) }

	#[cfg(feature = "nightly")]
	#[inline]
	fn fold<B, F>(self, init: B, f: F) -> B
	where
		F: FnMut(B, Self::Item) -> B,
	{
		// `fold` needs ownership, so this can't forward directly.
		I::try_fold(self.0, init, NeverShortCircuit::wrap_mut_2(f)).0
	}

	#[cfg(feature = "nightly")]
	#[inline]
	fn try_fold<B, F, R>(&mut self, init: B, f: F) -> R
	where
		F: FnMut(B, Self::Item) -> R,
		R: Try<Output = B>,
	{
		I::try_fold(self.0, init, f)
	}
}

impl<I: DoubleEndedIterator> DoubleEndedIterator for ByRefSized<'_, I> {
	#[inline]
	fn next_back(&mut self) -> Option<Self::Item> { I::next_back(self.0) }

	#[cfg(feature = "nightly")]
	#[inline]
	fn advance_back_by(&mut self, n: usize) -> Result<(), NonZero<usize>> { I::advance_back_by(self.0, n) }

	#[inline]
	fn nth_back(&mut self, n: usize) -> Option<Self::Item> { I::nth_back(self.0, n) }

	#[cfg(feature = "nightly")]
	#[inline]
	fn rfold<B, F>(self, init: B, f: F) -> B
	where
		F: FnMut(B, Self::Item) -> B,
	{
		// `rfold` needs ownership, so this can't forward directly.
		I::try_rfold(self.0, init, NeverShortCircuit::wrap_mut_2(f)).0
	}

	#[cfg(feature = "nightly")]
	#[inline]
	fn try_rfold<B, F, R>(&mut self, init: B, f: F) -> R
	where
		F: FnMut(B, Self::Item) -> R,
		R: Try<Output = B>,
	{
		I::try_rfold(self.0, init, f)
	}
}

/// An adapter for implementing non-try methods via the `Try` implementation.
///
/// Conceptually the same as `Result<T, !>`, but requiring less work in trait
/// solving and inhabited-ness checking and such, by being an obvious newtype
/// and not having `From` bounds lying around.
///
/// Not currently planned to be exposed publicly, so just `pub(crate)`.
#[repr(transparent)]
pub(crate) struct NeverShortCircuit<T>(pub T);

impl<T> NeverShortCircuit<T> {
	/// Wraps a unary function to produce one that wraps the output into a `NeverShortCircuit`.
	///
	/// This is useful for implementing infallible functions in terms of the `try_` ones,
	/// without accidentally capturing extra generic parameters in a closure.
	#[inline]
	pub(crate) fn wrap_mut_1<A>(mut f: impl FnMut(A) -> T) -> impl FnMut(A) -> NeverShortCircuit<T> {
		move |a| NeverShortCircuit(f(a))
	}

	#[inline]
	pub(crate) fn wrap_mut_2<A, B>(mut f: impl FnMut(A, B) -> T) -> impl FnMut(A, B) -> Self {
		move |a, b| NeverShortCircuit(f(a, b))
	}
}
