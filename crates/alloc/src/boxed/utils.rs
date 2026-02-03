/// Creates a struct that safely wraps a `FnOnce` closure in a `Box<dyn FnMut>`.
///
/// This macro generates a new struct with `new` and `execute` methods.
/// The `new` method takes any `FnOnce` closure matching the signature.
/// The `execute` method consumes the wrapper, guaranteeing the closure
/// is only called once.
///
/// # Example
///
/// ```
/// // 1. Define the wrapper type for a specific signature
/// fn_once_box!(
///     pub MyFnOnceWrapper,
///     (a: i32, b: &str) -> String
/// );
///
/// // 2. Use the generated struct
/// let message = String::from("hello");
///
/// // `new` takes a FnOnce closure
/// let wrapper = MyFnOnceWrapper::new(move |a: i32, b: &str| {
///     format!("{} - {} and {}", message, a, b)
/// });
///
/// // `execute` consumes the wrapper
/// let result = wrapper.execute(10, "world");
/// assert_eq!(result, "hello - 10 and world");
///
/// // This would fail to compile, as `wrapper` was moved:
/// // wrapper.execute(20, "again");
/// ```
#[macro_export]
macro_rules! once_box {
    // --- ARM 1: Matches struct with generics ---
    (
        $(#[$meta:meta])*
        $vis:vis $StructName:ident < $( $generic_params:tt ),* >
        ( $( $arg_name:ident : $arg_type:ty ),* ) -> $ret_type:ty
        $( where $( $where_clause:tt )+ )? // Optional where clause
    ) => {
        paste::paste! {
            mod [<__private_impl_ $StructName:snake>] {
                use saga_core::mem::MaybeUninit;
                use $crate::{Allocator, Global, cast_dyn, boxed::Box};

                /// A type-erased, 'call-once' wrapper struct.
                $(#[$meta])*
                pub struct $StructName < $( $generic_params ),* , A: Allocator = Global>
                $( where $( $where_clause )+ )?
                {
                    /// The internal, type-erased FnMut closure.
                    func: Box<dyn FnMut( $( $arg_type ),* ) -> $ret_type, A>,
                }

                impl< $( $generic_params ),* > $StructName < $( $generic_params ),* >
                $( where $( $where_clause )+ )?
                {
                    /// Creates a new wrapper from any `FnOnce` closure.
                    pub fn new<F>(closure: F) -> Self
                    where
                        F: FnOnce( $( $arg_type ),* ) -> $ret_type + 'static,
                    {

                        Self::new_in(closure, Global)
                    }
                }

                impl< $( $generic_params ),* , A: Allocator> $StructName < $( $generic_params ),* , A>
                $( where $( $where_clause )+ )?
                {
                    pub fn new_in<F>(closure: F, alloc: A) -> Self
                    where
                        // The `where` bound here is the key:
                        // We can use `FnOnce` in a `where` clause in stable Rust.
                        F: FnOnce( $( $arg_type ),* ) -> $ret_type + 'static,
                    {
                        // Store the FnOnce closure in MaybeUninit.
                        let closure = core::mem::MaybeUninit::new(closure);

                        // Create the FnMut wrapper.
                        // This 'move' closure moves the `MaybeUninit` struct.
                        let func_wrapper = move | $( $arg_name : $arg_type ),* | {
                            // Safety: The `execute` method below consumes `Self`,
                            // which drops this `Box` and this closure.
                            // This guarantees that this `FnMut` closure will
                            // only ever be called *once*.
                            unsafe {
                                // Read the closure from `MaybeUninit`, consuming it.
                                let f = closure.assume_init_read();

                                // Call the original FnOnce closure.
                                f( $( $arg_name ),* )
                            }
                        };

                        Self {
                            func: cast_dyn!(Box::new_in(func_wrapper, alloc)),
                        }
                    }

                    /// Executes the wrapped closure, consuming the wrapper.
                    pub fn call_once(mut self, $( $arg_name : $arg_type ),* ) -> $ret_type {
                        (self.func)( $( $arg_name ),* )
                    }
                }
            }

            // 5. Re-export the struct (but NOT the module)
            //    with the visibility the user requested.
            $vis use self::[<__private_impl_ $StructName:snake>]::$StructName;
        }
    };
    // --- ARM 2: Matches struct without generics ---
    (
        $(#[$meta:meta])*
        // 1. Visibility (e.g., `pub`)
        $vis:vis $StructName:ident
        // 2. Argument list (e.g., `(a: i32, b: &str)`)
        ( $( $arg_name:ident : $arg_type:ty ),* ) -> $ret_type:ty
    ) => {
        paste::paste! {
            mod [<__private_impl_ $StructName:snake>] {
                use saga_core::mem::MaybeUninit;
                use $crate::{Allocator, Global, cast_dyn, boxed::Box};

                /// A type-erased, 'call-once' wrapper struct.
                $(#[$meta])*
                pub struct $StructName<A: Allocator = Global> {
                    /// The internal, type-erased FnMut closure.
                    ///
                    /// This is private to ensure `execute` is the only way
                    /// to call it, providing the 'once' guarantee.
                    func: Box<dyn FnMut( $( $arg_type ),* ) -> $ret_type, A>,
                }

                impl $StructName {
                    /// Creates a new wrapper from any `FnOnce` closure.
                    ///
                    /// This function performs the 'trait erasure' by wrapping
                    /// the `FnOnce` closure in a `FnMut` closure that uses
                    /// `MaybeUninit` to safely move the closure out on
                    /// the first (and only) call.
                    pub fn new<F>(closure: F) -> Self
                    where
                        // The `where` bound here is the key:
                        // We can use `FnOnce` in a `where` clause in stable Rust.
                        F: FnOnce( $( $arg_type ),* ) -> $ret_type + 'static,
                    {
                        Self::new_in(closure, Global)
                    }
                }

                impl<A: Allocator> $StructName<A> {
                    pub fn new_in<F>(closure: F, alloc: A) -> Self
                    where
                        // The `where` bound here is the key:
                        // We can use `FnOnce` in a `where` clause in stable Rust.
                        F: FnOnce( $( $arg_type ),* ) -> $ret_type + 'static,
                    {
                        // Store the FnOnce closure in MaybeUninit.
                        let closure = core::mem::MaybeUninit::new(closure);

                        // Create the FnMut wrapper.
                        // This 'move' closure moves the `MaybeUninit` struct.
                        let func_wrapper = move | $( $arg_name : $arg_type ),* | {
                            // Safety: The `execute` method below consumes `Self`,
                            // which drops this `Box` and this closure.
                            // This guarantees that this `FnMut` closure will
                            // only ever be called *once*.
                            unsafe {
                                // Read the closure from `MaybeUninit`, consuming it.
                                let f = closure.assume_init_read();

                                // Call the original FnOnce closure.
                                f( $( $arg_name ),* )
                            }
                        };

                        Self {
                            func: cast_dyn!(Box::new_in(func_wrapper, alloc)),
                        }
                    }
                }

                impl<A: Allocator> $StructName<A> {
                    /// Executes the wrapped closure, consuming the wrapper.
                    ///
                    /// This method takes `self` by value (`mut self` here means
                    /// a mutable, owned `self`), which is the key to the
                    /// safety guarantee. Once this is called, the wrapper is
                    /// consumed and cannot be used again.
                    pub fn call_once(mut self, $( $arg_name : $arg_type ),* ) -> $ret_type {
                        // This is the standard syntax to call a `Box<dyn FnMut>`
                        // It translates to `FnMut::call_mut(&mut *self.func, ...)`
                        (self.func)( $( $arg_name ),* )
                    }
                }
            }

            // 5. Re-export the struct (but NOT the module)
            //    with the visibility the user requested.
            $vis use self::[<__private_impl_ $StructName:snake>]::$StructName;
        }
    }
}
