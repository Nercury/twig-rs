//! Typed filters, functions and tests: Rust closures whose parameter types stand for PHP parameter types
//! ([`TwigFilter::typed`](super::TwigFilter::typed), [`TwigFunction::typed`](super::TwigFunction::typed),
//! [`TwigTest::typed`](super::TwigTest::typed)).
//!
//! A PHP closure registered as a Twig callable declares its parameter types (`function (string $s, int $times = 1)`),
//! and PHP converts the arguments a template passes in coercive typing mode, the mode of compiled templates: `'3'`
//! becomes `3` for an `int`, `2.5` becomes `2` with the deprecation `Implicit conversion from float 2.5 to int loses
//! precision`, an array for a `string` is a `TypeError` (`{closure}(): Argument #1 ($s) must be of type string, array
//! given`), `null` passes only a nullable type. A typed Rust closure gets the same conversions
//! (`crate::value::param::verify_user_arg()`, the port of `zend_verify_arg_type()`), one [`TypedArg`] per parameter, and
//! returns a [`TypedReturn`].

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::marker::PhantomData;
use std::sync::Arc;

use crate::value::object::ObjectRef;
use crate::value::param::{DeclaredType, TypeMask, UserArg, verify_user_arg};
use crate::value::{Array, ArrayKey, PhpString, Value};

use super::callable::CallableParameter;
use super::runtime::{Call, CallResult};
use crate::vm::Exception;

/// A Rust type that stands for a PHP parameter type in a typed filter, function or test.
///
/// | Rust | PHP | the closure receives |
/// |---|---|---|
/// | `String` | `string` | the string, decoded as UTF-8 (invalid bytes become U+FFFD) |
/// | [`PhpString`] | `string` | the string's bytes |
/// | `i64` | `int` | the int |
/// | `f64` | `float` | the float |
/// | `bool` | `bool` | the bool |
/// | [`Array`] | `array` | the array |
/// | `Vec<Value>` | `array` | the array's values, in order (keys dropped) |
/// | [`ObjectRef`] | `object` | the object |
/// | [`Value`] | none (untyped) | the argument as it is |
/// | `Option<T>` | `?T` | `None` for `null`, else what `T` receives |
///
/// PHP converts the argument to the declared type first, in coercive mode (see the [module](self) documentation):
/// scalars convert to the other scalar types where PHP allows it (`'3'` and `3.0` to `int`, `1` to `float`, ints,
/// floats and bools to `string`, scalars to `bool`), objects with `__toString()` (such as `Markup`) to `string`,
/// everything else is a `TypeError`.
///
/// Other types can stand for a PHP type too: [`php_type`](Self::php_type) declares it (class types included,
/// `DeclaredType::new(&["App\\Money"], TypeMask::NONE)`), [`from_value`](Self::from_value) takes the checked value.
pub trait TypedArg: Sized {
    /// The declared PHP type.
    fn php_type() -> DeclaredType<'static>;

    /// The argument after PHP's check and conversion for [`php_type`](Self::php_type): a value of the declared type
    /// or an instance of one of its classes. `Err` gives the value back when it does not fit after all, which is
    /// reported as PHP's `TypeError`.
    ///
    /// # Errors
    ///
    /// The value, when it cannot be taken.
    fn from_value(value: Value) -> Result<Self, Value>;
}

impl TypedArg for Value {
    /// No type: every value passes as it is.
    fn php_type() -> DeclaredType<'static> {
        DeclaredType::builtin(TypeMask::MIXED)
    }

    fn from_value(value: Value) -> Result<Self, Value> {
        Ok(value)
    }
}

impl TypedArg for String {
    /// `string`.
    fn php_type() -> DeclaredType<'static> {
        DeclaredType::builtin(TypeMask::STRING)
    }

    /// The string decoded as UTF-8, invalid sequences replaced by U+FFFD.
    fn from_value(value: Value) -> Result<Self, Value> {
        match value {
            Value::String(s) => Ok(s.to_string_lossy().into_owned()),
            other => Err(other),
        }
    }
}

impl TypedArg for PhpString {
    /// `string`.
    fn php_type() -> DeclaredType<'static> {
        DeclaredType::builtin(TypeMask::STRING)
    }

    fn from_value(value: Value) -> Result<Self, Value> {
        match value {
            Value::String(s) => Ok(s),
            other => Err(other),
        }
    }
}

impl TypedArg for i64 {
    /// `int`.
    fn php_type() -> DeclaredType<'static> {
        DeclaredType::builtin(TypeMask::INT)
    }

    fn from_value(value: Value) -> Result<Self, Value> {
        match value {
            Value::Int(i) => Ok(i),
            other => Err(other),
        }
    }
}

impl TypedArg for f64 {
    /// `float`.
    fn php_type() -> DeclaredType<'static> {
        DeclaredType::builtin(TypeMask::FLOAT)
    }

    fn from_value(value: Value) -> Result<Self, Value> {
        match value {
            Value::Float(f) => Ok(f),
            other => Err(other),
        }
    }
}

impl TypedArg for bool {
    /// `bool`.
    fn php_type() -> DeclaredType<'static> {
        DeclaredType::builtin(TypeMask::BOOL)
    }

    fn from_value(value: Value) -> Result<Self, Value> {
        match value {
            Value::Bool(b) => Ok(b),
            other => Err(other),
        }
    }
}

impl TypedArg for Array {
    /// `array`.
    fn php_type() -> DeclaredType<'static> {
        DeclaredType::builtin(TypeMask::ARRAY)
    }

    fn from_value(value: Value) -> Result<Self, Value> {
        match value {
            Value::Array(a) => Ok(a),
            other => Err(other),
        }
    }
}

impl TypedArg for Vec<Value> {
    /// `array`.
    fn php_type() -> DeclaredType<'static> {
        DeclaredType::builtin(TypeMask::ARRAY)
    }

    /// The values of the array, in order.
    fn from_value(value: Value) -> Result<Self, Value> {
        match value {
            Value::Array(a) => Ok(a.into_iter().map(|(_, value)| value).collect()),
            other => Err(other),
        }
    }
}

impl TypedArg for ObjectRef {
    /// `object`.
    fn php_type() -> DeclaredType<'static> {
        DeclaredType::builtin(TypeMask::OBJECT)
    }

    fn from_value(value: Value) -> Result<Self, Value> {
        match value {
            Value::Object(o) => Ok(o),
            other => Err(other),
        }
    }
}

impl<T: TypedArg> TypedArg for Option<T> {
    /// `?T`: `T`'s type and `null`.
    fn php_type() -> DeclaredType<'static> {
        let ty = T::php_type();
        DeclaredType::new(ty.classes, ty.mask | TypeMask::NULL)
    }

    /// `None` for `null`.
    fn from_value(value: Value) -> Result<Self, Value> {
        match value {
            Value::Null => Ok(None),
            value => T::from_value(value).map(Some),
        }
    }
}

/// What a typed filter, function or test returns: a value, or a `Result` whose error is the exception the callable
/// throws.
///
/// Values are the types that convert into a [`Value`]: `()` (`null`), `bool`, the integer types (but `u8`), `f32`,
/// `f64`, `char`, `&str`, `String`, `Cow<str>`, [`PhpString`], [`Array`], [`ObjectRef`], [`Value`] (also the
/// [`Markup`](crate::Markup) values of [`Markup::html`](crate::Markup::html)), `Option<T>` (`None` is `null`), `Vec<T>`,
/// `HashMap` and `BTreeMap`. Errors are anything that converts into an [`Exception`]: a [`twig::Error`](crate::Error)
/// (a Twig `RuntimeError`, ...) or a [`PhpError`](crate::value::PhpError) (a PHP throwable, which the template wraps).
pub trait TypedReturn {
    /// The value, or the exception.
    ///
    /// # Errors
    ///
    /// The exception the callable throws.
    fn into_call_result(self) -> CallResult;
}

/// [`TypedReturn`] for types that convert into a [`Value`].
macro_rules! typed_return_values {
    ($($ty:ty),* $(,)?) => {$(
        impl TypedReturn for $ty {
            fn into_call_result(self) -> CallResult {
                Ok(Value::from(self))
            }
        }
    )*};
}

typed_return_values!(
    Value,
    bool,
    i8,
    i16,
    i32,
    i64,
    u16,
    u32,
    u64,
    isize,
    usize,
    i128,
    u128,
    f32,
    f64,
    char,
    &str,
    String,
    Cow<'_, str>,
    PhpString,
    Array,
    ObjectRef,
);

impl TypedReturn for () {
    /// `null`.
    fn into_call_result(self) -> CallResult {
        Ok(Value::Null)
    }
}

impl<T: Into<Value>> TypedReturn for Option<T> {
    /// `None` is `null`.
    fn into_call_result(self) -> CallResult {
        Ok(Value::from(self))
    }
}

impl<T: Into<Value>> TypedReturn for Vec<T> {
    /// A list.
    fn into_call_result(self) -> CallResult {
        Ok(Value::from(self))
    }
}

impl<K: Into<ArrayKey>, V: Into<Value>, S> TypedReturn for HashMap<K, V, S> {
    /// An array of the map's entries in its iteration order.
    fn into_call_result(self) -> CallResult {
        Ok(Value::from(self))
    }
}

impl<K: Into<ArrayKey>, V: Into<Value>> TypedReturn for BTreeMap<K, V> {
    /// An array of the map's entries in key order.
    fn into_call_result(self) -> CallResult {
        Ok(Value::from(self))
    }
}

impl<T: TypedReturn, E: Into<Exception>> TypedReturn for Result<T, E> {
    /// The value, or the exception the error converts into.
    fn into_call_result(self) -> CallResult {
        self.map_err(Into::into)?.into_call_result()
    }
}

/// The arguments of a call of a typed closure, bound to its PHP parameters; converted one by one by the closure
/// implementations of [`TypedFn`].
pub struct TypedArgs<'c, 'a> {
    call: &'c mut Call<'a>,
    values: std::vec::IntoIter<Value>,
    names: &'c [&'static str],
    first_position: u32,
    index: usize,
}

impl<'c, 'a> TypedArgs<'c, 'a> {
    /// The bound arguments of `call` (`values`) for the PHP parameters `names` (the input of a filter or test first),
    /// whose first is PHP's parameter `first_position` (1-based, after the parameters of the values Twig injects).
    pub(crate) fn new(
        call: &'c mut Call<'a>,
        values: Vec<Value>,
        names: &'c [&'static str],
        first_position: u32,
    ) -> Self {
        TypedArgs {
            call,
            values: values.into_iter(),
            names,
            first_position,
            index: 0,
        }
    }

    /// The next argument, converted for a parameter of type `T`: port of `zend_verify_arg_type()` in coercive mode
    /// (PHPSRC/Zend/zend_execute.c), with the `TypeError` `{closure}(): Argument #2 ($times) must be of type int,
    /// string given` (PHP 8.4+ names a closure `{closure:<file>:<line>}` and appends `, called in <file> on line
    /// <n>`: reference/deviations.md).
    fn next<T: TypedArg>(&mut self) -> CallResult<T> {
        let index = self.index;
        self.index += 1;
        // `bind()` gives one value per parameter; only the ignored input of a closure without parameters is extra
        let value = self.values.next().unwrap_or_default();
        let ty = T::php_type();
        let position = u32::try_from(index)
            .ok()
            .and_then(|i| self.first_position.checked_add(i))
            .unwrap_or(u32::MAX);
        let name = self.names.get(index).copied().unwrap_or_default();
        let arg = UserArg::new("{closure}", position, name);
        let value = verify_user_arg(value, &ty, &arg, self.call.diagnostics())?;
        T::from_value(value).map_err(|value| arg.type_error(&ty, &value).into())
    }
}

/// The marker of closures that take the [`Call`] first (in the type parameter of [`TypedFn`]).
#[doc(hidden)]
#[derive(Debug)]
pub enum WithCall {}

/// A closure that can be a typed filter, function or test: `Fn(A1, ..., An) -> R` or `Fn(&mut Call<'_>, A1, ..., An)
/// -> R` with up to 8 [`TypedArg`] parameters `A1`...`An` and a [`TypedReturn`] `R`. `M` only tells the closure kinds
/// apart and is inferred.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be a typed filter, function or test",
    label = "not a closure of `TypedArg` parameters returning a `TypedReturn`",
    note = "the parameters can be String, PhpString, i64, f64, bool, Array, Vec<Value>, ObjectRef, Value, Option<T> \
            (any `TypedArg`), up to 8, after an optional first `&mut Call<'_>`; the result a value (`TypedReturn`) \
            or a Result<T, E> with E: Into<Exception>"
)]
pub trait TypedFn<M>: Send + Sync + 'static {
    /// The PHP types of the closure's typed parameters.
    #[doc(hidden)]
    fn parameter_types() -> Vec<DeclaredType<'static>>;

    /// Converts the arguments and calls the closure.
    #[doc(hidden)]
    fn call_typed(&self, args: TypedArgs<'_, '_>) -> CallResult;
}

/// The [`TypedFn`] implementations of the closures of `n` typed parameters, with and without the [`Call`] first.
macro_rules! typed_fn {
    ($($arg:ident),*) => {
        impl<F, R, $($arg,)*> TypedFn<fn($($arg,)*) -> R> for F
        where
            F: Fn($($arg),*) -> R + Send + Sync + 'static,
            R: TypedReturn,
            $($arg: TypedArg,)*
        {
            fn parameter_types() -> Vec<DeclaredType<'static>> {
                vec![$($arg::php_type()),*]
            }

            #[allow(non_snake_case, unused_mut, unused_variables)]
            fn call_typed(&self, mut args: TypedArgs<'_, '_>) -> CallResult {
                $(let $arg = args.next::<$arg>()?;)*
                self($($arg),*).into_call_result()
            }
        }

        impl<F, R, $($arg,)*> TypedFn<(WithCall, fn($($arg,)*) -> R)> for F
        where
            F: Fn(&mut Call<'_>, $($arg),*) -> R + Send + Sync + 'static,
            R: TypedReturn,
            $($arg: TypedArg,)*
        {
            fn parameter_types() -> Vec<DeclaredType<'static>> {
                vec![$($arg::php_type()),*]
            }

            #[allow(non_snake_case, unused_mut)]
            fn call_typed(&self, mut args: TypedArgs<'_, '_>) -> CallResult {
                $(let $arg = args.next::<$arg>()?;)*
                self(args.call, $($arg),*).into_call_result()
            }
        }
    };
}

typed_fn!();
typed_fn!(A1);
typed_fn!(A1, A2);
typed_fn!(A1, A2, A3);
typed_fn!(A1, A2, A3, A4);
typed_fn!(A1, A2, A3, A4, A5);
typed_fn!(A1, A2, A3, A4, A5, A6);
typed_fn!(A1, A2, A3, A4, A5, A6, A7);
typed_fn!(A1, A2, A3, A4, A5, A6, A7, A8);

/// A typed closure behind a callable, without its marker type.
pub(crate) trait TypedBody: Send + Sync {
    fn call(&self, args: TypedArgs<'_, '_>) -> CallResult;
}

struct TypedClosure<F, M> {
    function: F,
    marker: PhantomData<fn() -> M>,
}

impl<F: TypedFn<M>, M> TypedBody for TypedClosure<F, M> {
    fn call(&self, args: TypedArgs<'_, '_>) -> CallResult {
        self.function.call_typed(args)
    }
}

/// The body of a callable made of the typed closure `function`.
pub(crate) fn body<M: 'static, F: TypedFn<M>>(function: F) -> Arc<dyn TypedBody> {
    Arc::new(TypedClosure {
        function,
        marker: PhantomData,
    })
}

/// A parameter marked with what its PHP type tells Twig's reflection: an `array` (or `?array`) parameter can be the
/// bucket of an `is_variadic` callable (`ReflectionNamedType::getName()` is `array`); a parameter whose type is made
/// of `int`, `float`, `bool` and `null` is safe from string coercion
/// (`CallableParameters::isStringCoercionSafe()`).
pub(crate) fn apply_type(
    mut parameter: CallableParameter,
    ty: &DeclaredType<'_>,
) -> CallableParameter {
    if ty.classes.is_empty() {
        let scalars = TypeMask::INT | TypeMask::FLOAT | TypeMask::BOOL | TypeMask::NULL;
        if ty.mask != TypeMask::NONE && scalars.contains(ty.mask) {
            parameter.coercion_safe = true;
        }
        if ty.mask == TypeMask::ARRAY || ty.mask == (TypeMask::ARRAY | TypeMask::NULL) {
            parameter.array_type = true;
        }
    }
    parameter
}
