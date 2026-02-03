/// We hide the `Try` trait in a private module, as it's only meant to be a
/// stable clone of the standard library's `Try` trait, as yet unstable.
mod private {
	//! The public parts of this private module are used to create traits
	//! that cannot be implemented outside of our own crate.  This way we
	//! can feel free to extend those traits without worrying about it
	//! being a breaking change for other implementations.

	use core::{
		convert::Infallible,
		ops::ControlFlow::{self, Break, Continue},
		task::Poll,
	};

	/// If this type is pub but not publicly reachable, third parties
	/// can't name it and can't implement traits using it.
	#[allow(missing_debug_implementations)]
	pub struct PrivateMarker;

	macro_rules! private_decl {
		() => {
			/// This trait is private; this method exists to make it
			/// impossible to implement outside the crate.
			#[doc(hidden)]
			fn __saga_private__(&self) -> $crate::ops::try_traits::private::PrivateMarker;
		};
	}

	macro_rules! private_impl {
		() => {
			fn __saga_private__(&self) -> $crate::ops::try_traits::private::PrivateMarker {
				$crate::ops::try_traits::private::PrivateMarker
			}
		};
	}

	/// Clone of `std::ops::Try`.
	///
	/// Implementing this trait is not permitted outside of `rayon`.
	pub trait Try {
		private_decl! {}

		type Output;
		type Residual;

		fn from_output(output: Self::Output) -> Self;

		fn from_residual(residual: Self::Residual) -> Self;

		fn branch(self) -> ControlFlow<Self::Residual, Self::Output>;
	}

	impl<B, C> Try for ControlFlow<B, C> {
		private_impl! {}

		type Output = C;
		type Residual = ControlFlow<B, Infallible>;

		fn from_output(output: Self::Output) -> Self { Continue(output) }

		fn from_residual(residual: Self::Residual) -> Self {
			match residual {
				Break(b) => Break(b),
				#[allow(unreachable_patterns)]
				Continue(_) => unreachable!(),
			}
		}

		fn branch(self) -> ControlFlow<Self::Residual, Self::Output> {
			match self {
				Continue(c) => Continue(c),
				Break(b) => Break(Break(b)),
			}
		}
	}

	impl<T> Try for Option<T> {
		private_impl! {}

		type Output = T;
		type Residual = Option<Infallible>;

		fn from_output(output: Self::Output) -> Self { Some(output) }

		fn from_residual(residual: Self::Residual) -> Self {
			match residual {
				None => None,
				#[allow(unreachable_patterns)]
				Some(_) => unreachable!(),
			}
		}

		fn branch(self) -> ControlFlow<Self::Residual, Self::Output> {
			match self {
				Some(c) => Continue(c),
				None => Break(None),
			}
		}
	}

	impl<T, E> Try for Result<T, E> {
		private_impl! {}

		type Output = T;
		type Residual = Result<Infallible, E>;

		fn from_output(output: Self::Output) -> Self { Ok(output) }

		fn from_residual(residual: Self::Residual) -> Self {
			match residual {
				Err(e) => Err(e),
				#[allow(unreachable_patterns)]
				Ok(_) => unreachable!(),
			}
		}

		fn branch(self) -> ControlFlow<Self::Residual, Self::Output> {
			match self {
				Ok(c) => Continue(c),
				Err(e) => Break(Err(e)),
			}
		}
	}

	impl<T, E> Try for Poll<Result<T, E>> {
		private_impl! {}

		type Output = Poll<T>;
		type Residual = Result<Infallible, E>;

		fn from_output(output: Self::Output) -> Self { output.map(Ok) }

		fn from_residual(residual: Self::Residual) -> Self {
			match residual {
				Err(e) => Poll::Ready(Err(e)),
				#[allow(unreachable_patterns)]
				Ok(_) => unreachable!(),
			}
		}

		fn branch(self) -> ControlFlow<Self::Residual, Self::Output> {
			match self {
				Poll::Pending => Continue(Poll::Pending),
				Poll::Ready(Ok(c)) => Continue(Poll::Ready(c)),
				Poll::Ready(Err(e)) => Break(Err(e)),
			}
		}
	}

	impl<T, E> Try for Poll<Option<Result<T, E>>> {
		private_impl! {}

		type Output = Poll<Option<T>>;
		type Residual = Result<Infallible, E>;

		fn from_output(output: Self::Output) -> Self {
			match output {
				Poll::Ready(o) => Poll::Ready(o.map(Ok)),
				Poll::Pending => Poll::Pending,
			}
		}

		fn from_residual(residual: Self::Residual) -> Self {
			match residual {
				Err(e) => Poll::Ready(Some(Err(e))),
				#[allow(unreachable_patterns)]
				Ok(_) => unreachable!(),
			}
		}

		fn branch(self) -> ControlFlow<Self::Residual, Self::Output> {
			match self {
				Poll::Pending => Continue(Poll::Pending),
				Poll::Ready(None) => Continue(Poll::Ready(None)),
				Poll::Ready(Some(Ok(c))) => Continue(Poll::Ready(Some(c))),
				Poll::Ready(Some(Err(e))) => Break(Err(e)),
			}
		}
	}
}
