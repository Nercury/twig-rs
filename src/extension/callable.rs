//! Filters, functions and tests: `Twig\TwigFilter`, `Twig\TwigFunction`, `Twig\TwigTest` and their base class
//! `Twig\AbstractTwigCallable` (TWIG/src/).
//!
//! A callable is the metadata the parser and the compiler need (name, options, node class, the PHP parameter list
//! used to bind named arguments) plus a runtime slot ([`PhpCallable::runtime`]) that the runtime phase fills.
//!
//! [`TwigFilter::typed`], [`TwigFunction::typed`] and [`TwigTest::typed`] build both from a Rust closure with typed
//! parameters, [`TwigFilter::from_fn`], [`TwigFunction::from_fn`] and [`TwigTest::from_fn`] from a closure receiving PHP
//! values and the list of its template parameters, with the options as builder methods ([`FilterBuilder`],
//! [`FunctionBuilder`], [`TestBuilder`]).

use std::any::Any;
use std::collections::HashSet;
use std::fmt;
use std::sync::{Arc, LazyLock, Mutex, OnceLock, PoisonError};

use crate::value::object::{FunctionKind, Param};
use crate::value::param::DeclaredType;
use crate::value::{Array, ArrayKey, PhpString, Value};

use crate::ast::{Arguments, ArrayKey as ConstantKey, ConstantValue, Expr};
use crate::deprecation::{Deprecation, DeprecationSink};
use crate::error::Result;
use crate::extension::runtime::{Call, CallResult, CallableRuntime};
use crate::extension::typed::{self, TypedArgs, TypedBody, TypedFn};
use crate::parser::Parser;

/// The callable behind a Twig filter, function or test, described the way PHP reflection sees it.
///
/// Twig keeps a PHP callable and reflects on it (`Twig\Util\ReflectionCallable`) to bind named arguments and to
/// report missing ones. twig-rs registers that reflection data explicitly: the parameter list (including the
/// parameters Twig injects: charset, environment, context, sandbox state and the filtered/tested value) and the
/// callable's reflection name. The implementation itself goes into [`runtime`](Self::runtime), filled by the
/// runtime phase.
#[derive(Clone)]
pub struct PhpCallable {
    inner: Arc<PhpCallableInner>,
}

struct PhpCallableInner {
    kind: CallableKind,
    parameters: Vec<CallableParameter>,
    runtime: OnceLock<Arc<dyn Any + Send + Sync>>,
}

/// What kind of PHP callable stands behind a Twig callable; it decides the name Twig's reflection reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallableKind {
    /// A plain PHP function such as `abs` or `range` (a string callable).
    Function(String),
    /// A class method, reported as `Class::method`.
    Method {
        /// The class name, e.g. `Twig\Extension\CoreExtension`.
        class: String,
        /// The method name.
        method: String,
    },
    /// A closure, reported as `Closure`.
    Closure,
}

/// One PHP parameter of a callable, as `ReflectionParameter` describes it.
#[derive(Debug, Clone, PartialEq)]
pub struct CallableParameter {
    /// The parameter name without `$`.
    pub name: String,
    /// Whether and how the parameter can be omitted.
    pub default: ParameterDefault,
    /// A PHP variadic parameter (`...$values`).
    pub variadic: bool,
    /// The parameter is declared with the `array` type (`array $arg = []` is the variadic bucket of Twig's
    /// `is_variadic` callables).
    pub array_type: bool,
    /// The declared PHP type proves that a value reaching the parameter cannot be converted to a string implicitly
    /// (Twig: `CallableParameters::isStringCoercionSafe()`: `int`, `float`, `bool`, `null`, `true`, `false`, a
    /// final class without `__toString()`, unions of such types); see
    /// [`string_coercion_safe`](Self::string_coercion_safe).
    pub coercion_safe: bool,
}

/// The default of a [`CallableParameter`].
#[derive(Debug, Clone, PartialEq)]
pub enum ParameterDefault {
    /// The parameter is required.
    Required,
    /// The parameter is optional without a default value PHP can reflect (variadics, some internal functions).
    Optional,
    /// The parameter has this default value.
    Value(ConstantValue),
}

impl CallableParameter {
    /// A required parameter.
    pub fn required(name: &str) -> Self {
        CallableParameter {
            name: name.to_owned(),
            default: ParameterDefault::Required,
            variadic: false,
            array_type: false,
            coercion_safe: false,
        }
    }

    /// A parameter with a default value: `ConstantValue::Null`, a string, an integer, a float or a bool
    /// (`CallableParameter::optional("times", 1)`).
    pub fn optional(name: &str, default: impl Into<ConstantValue>) -> Self {
        CallableParameter {
            name: name.to_owned(),
            default: ParameterDefault::Value(default.into()),
            variadic: false,
            array_type: false,
            coercion_safe: false,
        }
    }

    /// A PHP variadic parameter (`...$name`).
    pub fn variadic(name: &str) -> Self {
        CallableParameter {
            name: name.to_owned(),
            default: ParameterDefault::Optional,
            variadic: true,
            array_type: false,
            coercion_safe: false,
        }
    }

    /// Marks the parameter as declared with the `array` type.
    #[must_use]
    pub fn array(mut self) -> Self {
        self.array_type = true;
        self
    }

    /// Marks the parameter as typed so that no value reaching it can be converted to a string implicitly (an
    /// `int`, `float`, `bool` or `null` parameter, a final class without `__toString()`): the sandbox then does not
    /// wrap the argument passed to it in a `__toString()` check, as Twig does after reflecting the PHP type
    /// (`CallableParameters::isStringCoercionSafe()`).
    #[must_use]
    pub fn string_coercion_safe(mut self) -> Self {
        self.coercion_safe = true;
        self
    }

    /// `ReflectionParameter::isOptional()`.
    pub fn is_optional(&self) -> bool {
        !matches!(self.default, ParameterDefault::Required)
    }

    /// `ReflectionParameter::isDefaultValueAvailable()`.
    pub fn default_value(&self) -> Option<&ConstantValue> {
        match &self.default {
            ParameterDefault::Value(value) => Some(value),
            _ => None,
        }
    }
}

impl From<&str> for CallableParameter {
    /// A required parameter of this name ([`CallableParameter::required`]).
    fn from(name: &str) -> Self {
        CallableParameter::required(name)
    }
}

impl PhpCallable {
    /// A callable of the given kind with its full PHP parameter list.
    pub fn new(kind: CallableKind, parameters: Vec<CallableParameter>) -> Self {
        PhpCallable {
            inner: Arc::new(PhpCallableInner {
                kind,
                parameters,
                runtime: OnceLock::new(),
            }),
        }
    }

    /// A plain PHP function (`'abs'`).
    pub fn function(name: &str, parameters: Vec<CallableParameter>) -> Self {
        Self::new(CallableKind::Function(name.to_owned()), parameters)
    }

    /// A class method (`[Class::class, 'method']`).
    pub fn method(class: &str, method: &str, parameters: Vec<CallableParameter>) -> Self {
        Self::new(
            CallableKind::Method {
                class: class.to_owned(),
                method: method.to_owned(),
            },
            parameters,
        )
    }

    /// A closure.
    pub fn closure(parameters: Vec<CallableParameter>) -> Self {
        Self::new(CallableKind::Closure, parameters)
    }

    /// The kind of callable.
    pub fn kind(&self) -> &CallableKind {
        &self.inner.kind
    }

    /// All PHP parameters, injected ones included. Twig: `ReflectionFunctionAbstract::getParameters()`.
    pub fn parameters(&self) -> &[CallableParameter] {
        &self.inner.parameters
    }

    /// Twig: `ReflectionFunctionAbstract::getNumberOfRequiredParameters()`: the parameters up to the last required
    /// one.
    pub fn number_of_required_parameters(&self) -> usize {
        self.inner
            .parameters
            .iter()
            .rposition(|p| !p.is_optional())
            .map_or(0, |i| i + 1)
    }

    /// The name Twig's `ReflectionCallable::getName()` reports: `Class::method`, the function name or `Closure`.
    pub fn reflection_name(&self) -> String {
        match &self.inner.kind {
            CallableKind::Function(name) => name.clone(),
            CallableKind::Method { class, method } => format!("{class}::{method}"),
            CallableKind::Closure => "Closure".to_owned(),
        }
    }

    /// Whether this is the PHP function `name` (Twig compares string callables, e.g. `'range' === $callable`).
    pub fn is_php_function(&self, name: &str) -> bool {
        matches!(&self.inner.kind, CallableKind::Function(f) if f == name)
    }

    /// The runtime implementation, once the runtime phase has set it.
    pub fn runtime(&self) -> Option<&Arc<dyn Any + Send + Sync>> {
        self.inner.runtime.get()
    }

    /// Sets the runtime implementation (once; later calls return the rejected value).
    ///
    /// # Errors
    ///
    /// Returns `value` back when the slot is already filled.
    pub fn set_runtime(
        &self,
        value: Arc<dyn Any + Send + Sync>,
    ) -> std::result::Result<(), Arc<dyn Any + Send + Sync>> {
        self.inner.runtime.set(value)
    }
}

impl fmt::Debug for PhpCallable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PhpCallable")
            .field("kind", &self.inner.kind)
            .field("parameters", &self.inner.parameters)
            .field("runtime", &self.inner.runtime.get().is_some())
            .finish()
    }
}

/// Deprecation information of a callable. Twig: `Twig\DeprecatedCallableInfo` (TWIG/src/DeprecatedCallableInfo.php).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DeprecatedCallableInfo {
    /// The package that deprecated the callable (`trigger_deprecation()`'s `$package`).
    pub package: String,
    /// The version since which the callable is deprecated.
    pub version: String,
    /// The name of the replacement, if any.
    pub alt_name: Option<String>,
    /// The package of the replacement, if any.
    pub alt_package: Option<String>,
    /// The version of the replacement package, if any.
    pub alt_version: Option<String>,
}

impl DeprecatedCallableInfo {
    /// Twig: `new DeprecatedCallableInfo($package, $version)`.
    pub fn new(package: &str, version: &str) -> Self {
        DeprecatedCallableInfo {
            package: package.to_owned(),
            version: version.to_owned(),
            ..Default::default()
        }
    }

    /// The deprecation `triggerDeprecation()` raises for a callable of type `ty` (`filter`, `function`, `test`)
    /// named `name`, used in `file` (the source path, or its name when the path is empty) at `line`.
    ///
    /// Twig: `DeprecatedCallableInfo::triggerDeprecation()`.
    pub fn deprecation(
        &self,
        ty: &str,
        name: &[u8],
        file: Option<&str>,
        line: Option<i64>,
    ) -> Deprecation {
        let truthy = |s: &str| !s.is_empty() && s != "0";
        let mut message = format!(
            "Twig {} \"{}\" is deprecated",
            ucfirst(ty),
            String::from_utf8_lossy(name)
        );
        if let Some(alt_name) = self.alt_name.as_deref().filter(|s| truthy(s)) {
            message.push_str(&format!("; use \"{alt_name}\""));
            if let Some(alt_package) = self.alt_package.as_deref().filter(|s| truthy(s)) {
                message.push_str(&format!(" from the \"{alt_package}\" package"));
            }
            if let Some(alt_version) = self.alt_version.as_deref().filter(|s| truthy(s)) {
                message.push_str(&format!(" (available since version {alt_version})"));
            }
            message.push_str(" instead");
        }
        if let Some(file) = file.filter(|s| truthy(s)) {
            message.push_str(&format!(" in {file}"));
            if let Some(line) = line.filter(|&l| l != 0) {
                message.push_str(&format!(" at line {line}"));
            }
        }
        message.push('.');
        Deprecation::new(self.package.clone(), self.version.clone(), message)
    }
}

/// PHP `ucfirst()` (ASCII).
fn ucfirst(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => first.to_ascii_uppercase().to_string() + chars.as_str(),
        None => String::new(),
    }
}

/// Computes the strategies a filter or function call is safe for from its arguments (Twig's `is_safe_callback`).
pub type SafeCallback = Arc<dyn Fn(&Arguments) -> Vec<ConstantValue> + Send + Sync>;

/// Builds the node of a function call at parse time (Twig's `parser_callable` option): receives the parser, the
/// parsed arguments and the line of the `(` token.
pub type ParserCallable =
    Arc<dyn Fn(&mut Parser<'_>, Arguments, i64) -> Result<Expr> + Send + Sync>;

/// Creates the node of a filter call for a custom node class.
pub trait FilterNodeFactory: Send + Sync {
    /// The class name shown in dumps and error messages.
    fn class_name(&self) -> &str;
    /// Twig: `new $nodeClass($node, $filter, $arguments, $lineno)`.
    ///
    /// # Errors
    ///
    /// Whatever the node constructor reports.
    fn create(
        &self,
        node: Expr,
        filter: TwigFilter,
        arguments: Arguments,
        line: i64,
    ) -> Result<Expr>;
}

/// Creates the node of a function call for a custom node class.
pub trait FunctionNodeFactory: Send + Sync {
    /// The class name shown in dumps and error messages.
    fn class_name(&self) -> &str;
    /// Twig: `new $nodeClass($function, $arguments, $lineno)`.
    ///
    /// # Errors
    ///
    /// Whatever the node constructor reports.
    fn create(&self, function: TwigFunction, arguments: Arguments, line: i64) -> Result<Expr>;
}

/// Creates the node of a test for a custom node class.
pub trait TestNodeFactory: Send + Sync {
    /// The class name shown in dumps and error messages.
    fn class_name(&self) -> &str;
    /// Twig: `new $nodeClass($node, $test, $arguments, $lineno)`.
    ///
    /// # Errors
    ///
    /// Whatever the node constructor reports.
    fn create(
        &self,
        node: Expr,
        test: TwigTest,
        arguments: Option<Arguments>,
        line: i64,
    ) -> Result<Expr>;
}

/// The node class of a filter (Twig's `node_class` option).
#[derive(Clone, Default)]
pub enum FilterNodeClass {
    /// `Twig\Node\Expression\FilterExpression` (the default).
    #[default]
    Filter,
    /// `Twig\Node\Expression\Filter\DefaultFilter`.
    Default,
    /// `Twig\Node\Expression\Filter\EscapeFilter`.
    Escape,
    /// `Twig\Node\Expression\Filter\RawFilter`.
    Raw,
    /// A node class defined by an extension.
    Custom(Arc<dyn FilterNodeFactory>),
}

/// The node class of a function (Twig's `node_class` option).
#[derive(Clone, Default)]
pub enum FunctionNodeClass {
    /// `Twig\Node\Expression\FunctionExpression` (the default).
    #[default]
    Function,
    /// `Twig\Node\Expression\FunctionNode\EnumFunction`.
    Enum,
    /// `Twig\Node\Expression\FunctionNode\EnumCasesFunction`.
    EnumCases,
    /// `Twig\Node\Expression\FunctionNode\RenderSandboxedFunction`.
    RenderSandboxed,
    /// A node class defined by an extension.
    Custom(Arc<dyn FunctionNodeFactory>),
}

/// The node class of a test (Twig's `node_class` option).
#[derive(Clone, Default)]
pub enum TestNodeClass {
    /// `Twig\Node\Expression\TestExpression` (the default).
    #[default]
    Test,
    /// `Twig\Node\Expression\Test\ConstantTest`.
    Constant,
    /// `Twig\Node\Expression\Test\DefinedTest`.
    Defined,
    /// `Twig\Node\Expression\Test\DivisiblebyTest`.
    DivisibleBy,
    /// `Twig\Node\Expression\Test\EvenTest`.
    Even,
    /// `Twig\Node\Expression\Test\NonStringCoercingInputTest`.
    NonStringCoercingInput,
    /// `Twig\Node\Expression\Test\NullTest`.
    Null,
    /// `Twig\Node\Expression\Test\OddTest`.
    Odd,
    /// `Twig\Node\Expression\Test\SameasTest`.
    SameAs,
    /// `Twig\Node\Expression\Test\TrueTest`.
    True,
    /// A node class defined by an extension.
    Custom(Arc<dyn TestNodeFactory>),
}

macro_rules! debug_node_class {
    ($ty:ident { $($variant:ident),* }) => {
        impl fmt::Debug for $ty {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                match self {
                    $($ty::$variant => f.write_str(stringify!($variant)),)*
                    $ty::Custom(factory) => write!(f, "Custom({})", factory.class_name()),
                }
            }
        }
    };
}

debug_node_class!(FilterNodeClass {
    Filter,
    Default,
    Escape,
    Raw
});
debug_node_class!(FunctionNodeClass {
    Function,
    Enum,
    EnumCases,
    RenderSandboxed
});
debug_node_class!(TestNodeClass {
    Test,
    Constant,
    Defined,
    DivisibleBy,
    Even,
    NonStringCoercingInput,
    Null,
    Odd,
    SameAs,
    True
});

/// The options of a filter. Twig: the `$options` of `new TwigFilter()` merged with the defaults of
/// `AbstractTwigCallable::__construct()` and `TwigFilter::__construct()`.
///
/// The legacy `deprecated`/`deprecating_package`/`alternative` options (deprecated since Twig 3.15) are not
/// supported; use `deprecation_info`.
#[derive(Clone, Default)]
pub struct FilterOptions {
    /// Pass the environment.
    pub needs_environment: bool,
    /// Pass the context.
    pub needs_context: bool,
    /// Pass the charset.
    pub needs_charset: bool,
    /// Pass whether the template is sandboxed.
    pub needs_is_sandboxed: bool,
    /// Collect extra arguments.
    pub is_variadic: bool,
    /// Allowed in the sandbox without being listed in the policy.
    pub always_allowed_in_sandbox: bool,
    /// Deprecation information.
    pub deprecation_info: Option<DeprecatedCallableInfo>,
    /// The strategies the output is safe for.
    pub is_safe: Option<Vec<ConstantValue>>,
    /// Computes the strategies the output is safe for from the arguments.
    pub is_safe_callback: Option<SafeCallback>,
    /// Escape the input with this strategy first, unless it is safe for it.
    pub pre_escape: Option<String>,
    /// The strategies for which the safety of the input carries over to the output.
    pub preserves_safety: Option<Vec<ConstantValue>>,
    /// The node class.
    pub node_class: FilterNodeClass,
}

/// The options of a function. Twig: the `$options` of `new TwigFunction()` with the defaults applied.
#[derive(Clone, Default)]
pub struct FunctionOptions {
    /// Pass the environment.
    pub needs_environment: bool,
    /// Pass the context.
    pub needs_context: bool,
    /// Pass the charset.
    pub needs_charset: bool,
    /// Pass whether the template is sandboxed.
    pub needs_is_sandboxed: bool,
    /// Collect extra arguments.
    pub is_variadic: bool,
    /// Allowed in the sandbox without being listed in the policy.
    pub always_allowed_in_sandbox: bool,
    /// Deprecation information.
    pub deprecation_info: Option<DeprecatedCallableInfo>,
    /// The strategies the output is safe for.
    pub is_safe: Option<Vec<ConstantValue>>,
    /// Computes the strategies the output is safe for from the arguments.
    pub is_safe_callback: Option<SafeCallback>,
    /// The node class.
    pub node_class: FunctionNodeClass,
    /// Builds the node at parse time instead of the node class.
    pub parser_callable: Option<ParserCallable>,
}

/// The options of a test. Twig: the `$options` of `new TwigTest()` with the defaults applied.
///
/// `needs_environment`, `needs_context` and `needs_charset` are kept because Twig counts them in
/// `getMinimalNumberOfRequiredArguments()`, but tests never receive these values (`TwigTest::needsCharset()` and
/// friends return `false`).
#[derive(Clone, Default)]
pub struct TestOptions {
    /// Counted in the minimal number of arguments, never passed.
    pub needs_environment: bool,
    /// Counted in the minimal number of arguments, never passed.
    pub needs_context: bool,
    /// Counted in the minimal number of arguments, never passed.
    pub needs_charset: bool,
    /// Pass whether the template is sandboxed.
    pub needs_is_sandboxed: bool,
    /// Collect extra arguments.
    pub is_variadic: bool,
    /// Allowed in the sandbox without being listed in the policy.
    pub always_allowed_in_sandbox: bool,
    /// Deprecation information.
    pub deprecation_info: Option<DeprecatedCallableInfo>,
    /// The node class.
    pub node_class: TestNodeClass,
    /// The test takes exactly one argument, which may be written without parentheses (`same as`).
    pub one_mandatory_argument: bool,
}

/// The type of a callable: `filter`, `function` or `test` (Twig's `getType()`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CallableType {
    /// `filter`.
    Filter,
    /// `function`.
    Function,
    /// `test`.
    Test,
}

impl CallableType {
    /// `filter`, `function` or `test`.
    pub fn as_str(self) -> &'static str {
        match self {
            CallableType::Filter => "filter",
            CallableType::Function => "function",
            CallableType::Test => "test",
        }
    }
}

macro_rules! callable_type {
    (
        $(#[$doc:meta])*
        $name:ident, $options:ident, $php_class:literal, $ty:expr, $extra_required:expr
    ) => {
        $(#[$doc])*
        #[derive(Clone)]
        pub struct $name {
            def: Arc<($options, Option<PhpCallable>)>,
            name: Vec<u8>,
            dynamic_name: Vec<u8>,
            arguments: Vec<Vec<u8>>,
        }

        impl $name {
            /// Twig: `new TwigXxx($name, $callable, $options)`.
            pub fn new(name: impl Into<Vec<u8>>, callable: Option<PhpCallable>, options: $options) -> Self {
                let name = name.into();
                $name {
                    def: Arc::new((options, callable)),
                    dynamic_name: name.clone(),
                    name,
                    arguments: Vec::new(),
                }
            }

            /// The name (for a dynamic callable matched through a `*` pattern: the name used in the template).
            /// Twig: `getName()`.
            pub fn name(&self) -> &[u8] {
                &self.name
            }

            /// The registered name, which may contain `*`. Twig: `getDynamicName()`.
            pub fn dynamic_name(&self) -> &[u8] {
                &self.dynamic_name
            }

            /// The parts of the name matched by the `*` of the registered name. Twig: `getArguments()`.
            pub fn arguments(&self) -> &[Vec<u8>] {
                &self.arguments
            }

            /// The options.
            pub fn options(&self) -> &$options {
                &self.def.0
            }

            /// The PHP callable, `None` for Twig's `null` callable. Twig: `getCallable()`.
            pub fn callable(&self) -> Option<&PhpCallable> {
                self.def.1.as_ref()
            }

            /// Twig: `getType()`.
            pub fn callable_type(&self) -> CallableType {
                $ty
            }

            /// Twig: `needsIsSandboxed()`.
            pub fn needs_is_sandboxed(&self) -> bool {
                self.def.0.needs_is_sandboxed
            }

            /// Twig: `isVariadic()`.
            pub fn is_variadic(&self) -> bool {
                self.def.0.is_variadic
            }

            /// Twig: `isAlwaysAllowedInSandbox()`.
            pub fn is_always_allowed_in_sandbox(&self) -> bool {
                self.def.0.always_allowed_in_sandbox
            }

            /// Twig: `isDeprecated()`.
            pub fn is_deprecated(&self) -> bool {
                self.def.0.deprecation_info.is_some()
            }

            /// The deprecation information, if the callable is deprecated.
            pub fn deprecation_info(&self) -> Option<&DeprecatedCallableInfo> {
                self.def.0.deprecation_info.as_ref()
            }

            /// Reports the deprecation of a deprecated callable (nothing otherwise).
            ///
            /// Twig: `triggerDeprecation($file, $line)`.
            pub fn trigger_deprecation(
                &self,
                file: Option<&str>,
                line: Option<i64>,
                deprecations: &mut dyn DeprecationSink,
            ) {
                if let Some(info) = &self.def.0.deprecation_info {
                    deprecations.report(info.deprecation($ty.as_str(), &self.name, file, line));
                }
            }

            /// A copy for a name matched through a `*` pattern. Twig: `withDynamicArguments()`.
            #[must_use]
            pub fn with_dynamic_arguments(
                &self,
                name: Vec<u8>,
                dynamic_name: Vec<u8>,
                arguments: Vec<Vec<u8>>,
            ) -> Self {
                $name {
                    def: Arc::clone(&self.def),
                    name,
                    dynamic_name,
                    arguments,
                }
            }

            /// The number of PHP arguments Twig passes before the template arguments: the injected values, the
            /// dynamic-name parts and, for filters and tests, the input. Twig: `getMinimalNumberOfRequiredArguments()`.
            pub fn minimal_number_of_required_arguments(&self) -> usize {
                let o = &self.def.0;
                usize::from(o.needs_charset)
                    + usize::from(o.needs_environment)
                    + usize::from(o.needs_context)
                    + usize::from(o.needs_is_sandboxed)
                    + self.arguments.len()
                    + $extra_required
            }

            /// Whether two handles are the same registered callable (same definition, same name).
            pub fn ptr_eq(&self, other: &Self) -> bool {
                Arc::ptr_eq(&self.def, &other.def) && self.name == other.name
            }
        }

        /// `Twig\TwigXxx(<name>)`, Twig's `__toString()`.
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}({})", $php_class, String::from_utf8_lossy(&self.name))
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{self}")
            }
        }

        /// Callables compare by identity of their definition and by name.
        impl PartialEq for $name {
            fn eq(&self, other: &Self) -> bool {
                self.ptr_eq(other)
            }
        }
    };
}

callable_type!(
    /// A filter. Twig: `Twig\TwigFilter` (TWIG/src/TwigFilter.php).
    TwigFilter,
    FilterOptions,
    "Twig\\TwigFilter",
    CallableType::Filter,
    1
);
callable_type!(
    /// A function. Twig: `Twig\TwigFunction` (TWIG/src/TwigFunction.php).
    TwigFunction,
    FunctionOptions,
    "Twig\\TwigFunction",
    CallableType::Function,
    0
);
callable_type!(
    /// A test. Twig: `Twig\TwigTest` (TWIG/src/TwigTest.php).
    TwigTest,
    TestOptions,
    "Twig\\TwigTest",
    CallableType::Test,
    1
);

impl TwigFilter {
    /// Twig: `needsCharset()`.
    pub fn needs_charset(&self) -> bool {
        self.options().needs_charset
    }

    /// Twig: `needsEnvironment()`.
    pub fn needs_environment(&self) -> bool {
        self.options().needs_environment
    }

    /// Twig: `needsContext()`.
    pub fn needs_context(&self) -> bool {
        self.options().needs_context
    }

    /// The node class. Twig: `getNodeClass()`.
    pub fn node_class(&self) -> &FilterNodeClass {
        &self.options().node_class
    }

    /// The strategies the output is safe for: `is_safe`, else `is_safe_callback($arguments)`, else none.
    /// Twig: `TwigFilter::getSafe()`.
    pub fn safe(&self, arguments: &Arguments) -> Vec<ConstantValue> {
        let o = self.options();
        if let Some(safe) = &o.is_safe {
            return safe.clone();
        }
        if let Some(callback) = &o.is_safe_callback {
            return callback(arguments);
        }
        Vec::new()
    }

    /// Twig: `getPreservesSafety()`.
    pub fn preserves_safety(&self) -> &[ConstantValue] {
        self.options().preserves_safety.as_deref().unwrap_or(&[])
    }

    /// Twig: `getPreEscape()`.
    pub fn pre_escape(&self) -> Option<&str> {
        self.options().pre_escape.as_deref()
    }
}

impl TwigFunction {
    /// Twig: `needsCharset()`.
    pub fn needs_charset(&self) -> bool {
        self.options().needs_charset
    }

    /// Twig: `needsEnvironment()`.
    pub fn needs_environment(&self) -> bool {
        self.options().needs_environment
    }

    /// Twig: `needsContext()`.
    pub fn needs_context(&self) -> bool {
        self.options().needs_context
    }

    /// The node class. Twig: `getNodeClass()`.
    pub fn node_class(&self) -> &FunctionNodeClass {
        &self.options().node_class
    }

    /// Twig: `getParserCallable()`.
    pub fn parser_callable(&self) -> Option<&ParserCallable> {
        self.options().parser_callable.as_ref()
    }

    /// The strategies the output is safe for. Twig: `TwigFunction::getSafe()`.
    pub fn safe(&self, arguments: &Arguments) -> Vec<ConstantValue> {
        let o = self.options();
        if let Some(safe) = &o.is_safe {
            return safe.clone();
        }
        if let Some(callback) = &o.is_safe_callback {
            return callback(arguments);
        }
        Vec::new()
    }
}

impl TwigTest {
    /// Always `false`: tests never receive the charset. Twig: `TwigTest::needsCharset()`.
    pub fn needs_charset(&self) -> bool {
        false
    }

    /// Always `false`. Twig: `TwigTest::needsEnvironment()`.
    pub fn needs_environment(&self) -> bool {
        false
    }

    /// Always `false`. Twig: `TwigTest::needsContext()`.
    pub fn needs_context(&self) -> bool {
        false
    }

    /// The node class. Twig: `getNodeClass()`.
    pub fn node_class(&self) -> &TestNodeClass {
        &self.options().node_class
    }

    /// Twig: `hasOneMandatoryArgument()`.
    pub fn has_one_mandatory_argument(&self) -> bool {
        self.options().one_mandatory_argument
    }
}

/// A callable of any type, as stored in an AST attribute or passed to the argument binder.
#[derive(Debug, Clone, PartialEq)]
pub enum TwigCallable {
    /// A filter.
    Filter(TwigFilter),
    /// A function.
    Function(TwigFunction),
    /// A test.
    Test(TwigTest),
}

impl TwigCallable {
    /// Twig: `getName()`.
    pub fn name(&self) -> &[u8] {
        match self {
            TwigCallable::Filter(c) => c.name(),
            TwigCallable::Function(c) => c.name(),
            TwigCallable::Test(c) => c.name(),
        }
    }

    /// Twig: `getType()`.
    pub fn callable_type(&self) -> CallableType {
        match self {
            TwigCallable::Filter(_) => CallableType::Filter,
            TwigCallable::Function(_) => CallableType::Function,
            TwigCallable::Test(_) => CallableType::Test,
        }
    }

    /// Twig: `getCallable()`.
    pub fn callable(&self) -> Option<&PhpCallable> {
        match self {
            TwigCallable::Filter(c) => c.callable(),
            TwigCallable::Function(c) => c.callable(),
            TwigCallable::Test(c) => c.callable(),
        }
    }

    /// Twig: `isVariadic()`.
    pub fn is_variadic(&self) -> bool {
        match self {
            TwigCallable::Filter(c) => c.is_variadic(),
            TwigCallable::Function(c) => c.is_variadic(),
            TwigCallable::Test(c) => c.is_variadic(),
        }
    }

    /// Twig: `getMinimalNumberOfRequiredArguments()`.
    pub fn minimal_number_of_required_arguments(&self) -> usize {
        match self {
            TwigCallable::Filter(c) => c.minimal_number_of_required_arguments(),
            TwigCallable::Function(c) => c.minimal_number_of_required_arguments(),
            TwigCallable::Test(c) => c.minimal_number_of_required_arguments(),
        }
    }

    /// Twig: `needsCharset()`.
    pub fn needs_charset(&self) -> bool {
        match self {
            TwigCallable::Filter(c) => c.needs_charset(),
            TwigCallable::Function(c) => c.needs_charset(),
            TwigCallable::Test(c) => c.needs_charset(),
        }
    }

    /// Twig: `needsEnvironment()`.
    pub fn needs_environment(&self) -> bool {
        match self {
            TwigCallable::Filter(c) => c.needs_environment(),
            TwigCallable::Function(c) => c.needs_environment(),
            TwigCallable::Test(c) => c.needs_environment(),
        }
    }

    /// Twig: `needsContext()`.
    pub fn needs_context(&self) -> bool {
        match self {
            TwigCallable::Filter(c) => c.needs_context(),
            TwigCallable::Function(c) => c.needs_context(),
            TwigCallable::Test(c) => c.needs_context(),
        }
    }

    /// Twig: `CallExpression::needsIsSandboxed()`.
    pub fn needs_is_sandboxed(&self) -> bool {
        match self {
            TwigCallable::Filter(c) => c.needs_is_sandboxed(),
            TwigCallable::Function(c) => c.needs_is_sandboxed(),
            TwigCallable::Test(c) => c.needs_is_sandboxed(),
        }
    }

    /// The dynamic-name arguments. Twig: `getArguments()`.
    pub fn dynamic_arguments(&self) -> &[Vec<u8>] {
        match self {
            TwigCallable::Filter(c) => c.arguments(),
            TwigCallable::Function(c) => c.arguments(),
            TwigCallable::Test(c) => c.arguments(),
        }
    }
}

impl fmt::Display for TwigCallable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TwigCallable::Filter(c) => c.fmt(f),
            TwigCallable::Function(c) => c.fmt(f),
            TwigCallable::Test(c) => c.fmt(f),
        }
    }
}

// ---- callables made of Rust closures ------------------------------------------------------------------------------

impl TwigFilter {
    /// A filter made of a Rust closure with typed parameters: the first receives the filtered value, the others the
    /// template arguments. Each parameter type stands for a PHP parameter type (`String` for `string`, `i64` for
    /// `int`, `f64` for `float`, `bool`, [`Array`] for `array`, `Option<T>` for `?T`, [`Value`] for an untyped
    /// parameter; see [`TypedArg`](super::TypedArg)), and the arguments are converted exactly as PHP converts the
    /// arguments of a typed closure in coercive mode, with PHP's `TypeError`s and deprecations. The closure returns a
    /// value ([`TypedReturn`](super::TypedReturn): strings, numbers, `bool`, `Option`, `Vec`, [`Value`], `Markup`
    /// values, ...) or a `Result` whose error is the exception the filter throws.
    ///
    /// The template parameters are named `arg1`, `arg2`, ... until [`params`](FilterBuilder::params) names them and
    /// gives them defaults; Twig's options are the other methods of the returned [`FilterBuilder`]. A closure whose
    /// first parameter is `&mut Call<'_>` also gets the [`Call`] (the environment, the context of a `needs_context`
    /// filter, PHP diagnostics). [`from_fn`](Self::from_fn) gives full control over the conversions.
    ///
    /// ```
    /// use twig::extension::CallableParameter;
    /// use twig::{Environment, TwigFilter, context, loader::ArrayLoader};
    ///
    /// let env = Environment::new(ArrayLoader::new([(
    ///     "index",
    ///     "{{ name|shout }} {{ name|repeat(3) }} {{ 'ab'|repeat(times: '2', sep: '-') }} {{ 7|repeat }}",
    /// )]));
    /// env.add_filter(TwigFilter::typed("shout", |s: String| s.to_uppercase() + "!"))?;
    /// env.add_filter(
    ///     TwigFilter::typed("repeat", |s: String, times: i64, sep: String| {
    ///         vec![s; usize::try_from(times).unwrap_or(0)].join(&sep)
    ///     })
    ///     .params([CallableParameter::optional("times", 2), CallableParameter::optional("sep", "")]),
    /// )?;
    /// assert_eq!(env.render("index", context! { name => "hey" })?, "HEY! heyheyhey ab-ab 77");
    ///
    /// // `{{ [1]|shout }}` throws PHP's TypeError, which the template wraps
    /// let env = Environment::new(ArrayLoader::new([("index", "{{ [1]|shout }}")]));
    /// env.add_filter(TwigFilter::typed("shout", |s: String| s.to_uppercase() + "!"))?;
    /// assert_eq!(
    ///     env.render("index", context! {}).unwrap_err().to_string(),
    ///     "An exception has been thrown during the rendering of a template (\"{closure}(): Argument #1 ($value) \
    ///      must be of type string, array given\") in \"index\" at line 1.",
    /// );
    /// # Ok::<(), twig::Error>(())
    /// ```
    pub fn typed<M, F>(name: impl Into<Vec<u8>>, function: F) -> FilterBuilder
    where
        M: 'static,
        F: TypedFn<M>,
    {
        FilterBuilder {
            name: name.into(),
            signature: Signature::typed(true, F::parameter_types()),
            body: Body::typed(function),
            options: FilterOptions::default(),
        }
    }

    /// A filter made of a Rust closure that receives the arguments as PHP values: `parameters` are the template
    /// arguments the filter takes after its input, `function` the implementation. Twig's options are methods of the
    /// returned [`FilterBuilder`], whose [`build`](FilterBuilder::build) makes the filter. [`typed`](Self::typed) is
    /// shorter when PHP's conversions of typed parameters are what the filter needs.
    ///
    /// The parameters are PHP parameters (see [`CallableParameter`]): Twig binds named template arguments to them by
    /// name, fills skipped optional ones with their defaults and reports missing ones (`Value for argument "x" is
    /// required for filter "f".`); a trailing [variadic](CallableParameter::variadic) one collects the extra arguments
    /// of an [`is_variadic`](FilterBuilder::is_variadic) filter.
    ///
    /// `function` receives the [`Call`] and the arguments: the input, then one value per parameter, as PHP binds the
    /// arguments of a closure `function ($value, $a, $b = 1)`: the argument given, else the parameter's default; a
    /// variadic parameter gets an array of the remaining arguments (named ones under their names). Arguments unpacked with
    /// `...` are bound the same way, with PHP's errors (`ArgumentCountError: Too few arguments to function
    /// {closure}(), 1 passed and exactly 2 expected`, `Error: Unknown named parameter $x`). The values Twig injects
    /// with `needs_context`, `needs_environment`, `needs_charset` and `needs_is_sandboxed`, and the parts of a
    /// dynamic name (`*`), come from the [`Call`] ([`Call::context`], [`Call::env`], [`Call::charset`],
    /// [`Call::is_sandboxed`], [`Call::dynamic_arguments`]). The result is anything that converts into a [`Value`],
    /// or the exception the filter throws (`?` converts [`Error`](crate::Error)s and
    /// [`PhpError`](crate::value::PhpError)s).
    ///
    /// ```
    /// use twig::extension::{CallableParameter, TwigFilter};
    /// use twig::value::convert;
    /// use twig::{Environment, context, loader::ArrayLoader};
    ///
    /// let env = Environment::new(ArrayLoader::new([("index", "{{ text|wrap('em') }}")]));
    /// let mut wrap = TwigFilter::from_fn("wrap", [CallableParameter::required("tag")], |call, args| {
    ///     let [text, tag] = args else { unreachable!() };
    ///     let text = convert::to_string(text, call.diagnostics())?;
    ///     let tag = convert::to_string(tag, call.diagnostics())?;
    ///     Ok(format!("<{tag}>{text}</{tag}>"))
    /// });
    /// // the output is HTML; the input gets escaped first
    /// wrap.is_safe(["html"]).pre_escape("html");
    /// env.add_filter(wrap.build())?;
    /// assert_eq!(env.render("index", context! { text => "<b>" })?, "<em>&lt;b&gt;</em>");
    /// # Ok::<(), twig::Error>(())
    /// ```
    pub fn from_fn<R, F>(
        name: impl Into<Vec<u8>>,
        parameters: impl IntoIterator<Item = CallableParameter>,
        function: F,
    ) -> FilterBuilder
    where
        R: Into<Value>,
        F: Fn(&mut Call<'_>, &[Value]) -> CallResult<R> + Send + Sync + 'static,
    {
        FilterBuilder {
            name: name.into(),
            signature: Signature::untyped(true, parameters.into_iter().collect()),
            body: Body::values(function),
            options: FilterOptions::default(),
        }
    }
}

impl TwigFunction {
    /// A function made of a Rust closure with typed parameters, one per template argument; see
    /// [`TwigFilter::typed`] for the parameter and return types, the conversions and the names. The options are the
    /// methods of the returned [`FunctionBuilder`].
    ///
    /// ```
    /// use twig::extension::{Call, CallableParameter, ConstantValue};
    /// use twig::{Environment, TwigFunction, Value, context, loader::ArrayLoader};
    ///
    /// let env = Environment::new(ArrayLoader::new([(
    ///     "index",
    ///     "{{ greet() }}, {{ greet('Bob') }}, {{ percent(1, 3) }}, {{ percent(total: 0, part: 1) ?? 'n/a' }}",
    /// )]));
    /// // without a name, the `user` of the template's context: the closure takes the `Call` first
    /// let mut greet = TwigFunction::typed("greet", |call: &mut Call<'_>, name: Option<String>| {
    ///     let user = call.context().get_str(b"user").and_then(Value::as_str).map(ToString::to_string);
    ///     format!("Hello {}", name.or(user).unwrap_or_default())
    /// });
    /// greet.params([CallableParameter::optional("name", ConstantValue::Null)]).needs_context();
    /// env.add_function(greet)?;
    /// env.add_function(
    ///     TwigFunction::typed("percent", |part: f64, total: f64| {
    ///         (total != 0.0).then(|| format!("{:.1}%", part / total * 100.0))
    ///     })
    ///     .params(["part", "total"]),
    /// )?;
    /// assert_eq!(
    ///     env.render("index", context! { user => "Alice" })?,
    ///     "Hello Alice, Hello Bob, 33.3%, n/a",
    /// );
    /// # Ok::<(), twig::Error>(())
    /// ```
    pub fn typed<M, F>(name: impl Into<Vec<u8>>, function: F) -> FunctionBuilder
    where
        M: 'static,
        F: TypedFn<M>,
    {
        FunctionBuilder {
            name: name.into(),
            signature: Signature::typed(false, F::parameter_types()),
            body: Body::typed(function),
            options: FunctionOptions::default(),
        }
    }

    /// A function made of a Rust closure that receives the arguments as PHP values: `parameters` are its template
    /// arguments, `function` the implementation. Twig's options are methods of the returned [`FunctionBuilder`], whose
    /// [`build`](FunctionBuilder::build) makes the function.
    ///
    /// `function` receives the [`Call`] and one value per parameter (the argument given, else the default); see
    /// [`TwigFilter::from_fn`] for the parameters, the binding of the arguments and the result.
    ///
    /// ```
    /// use twig::extension::{CallableParameter, ConstantValue, TwigFunction};
    /// use twig::value::convert;
    /// use twig::{Environment, Value, context, loader::ArrayLoader};
    ///
    /// let env = Environment::new(ArrayLoader::new([("index", "{{ greet() }}, {{ greet('Bob') }}")]));
    /// let mut greet = TwigFunction::from_fn(
    ///     "greet",
    ///     [CallableParameter::optional("name", ConstantValue::Null)],
    ///     |call, args| {
    ///         // without a name, the `user` of the template's context
    ///         let name = match &args[0] {
    ///             Value::Null => call.context().get_str(b"user").cloned().unwrap_or_default(),
    ///             name => name.clone(),
    ///         };
    ///         Ok(format!("Hello {}", convert::to_string(&name, call.diagnostics())?))
    ///     },
    /// );
    /// greet.needs_context();
    /// env.add_function(greet.build())?;
    /// assert_eq!(env.render("index", context! { user => "Alice" })?, "Hello Alice, Hello Bob");
    /// # Ok::<(), twig::Error>(())
    /// ```
    pub fn from_fn<R, F>(
        name: impl Into<Vec<u8>>,
        parameters: impl IntoIterator<Item = CallableParameter>,
        function: F,
    ) -> FunctionBuilder
    where
        R: Into<Value>,
        F: Fn(&mut Call<'_>, &[Value]) -> CallResult<R> + Send + Sync + 'static,
    {
        FunctionBuilder {
            name: name.into(),
            signature: Signature::untyped(false, parameters.into_iter().collect()),
            body: Body::values(function),
            options: FunctionOptions::default(),
        }
    }
}

impl TwigTest {
    /// A test made of a Rust closure with typed parameters, typically returning a `bool`: the first receives the
    /// tested value, the others the template arguments; see [`TwigFilter::typed`] for the parameter and return types,
    /// the conversions and the names. The options are the methods of the returned [`TestBuilder`].
    ///
    /// ```
    /// use twig::{Environment, TwigTest, context, loader::ArrayLoader};
    ///
    /// let env = Environment::new(ArrayLoader::new([(
    ///     "index",
    ///     "{% for n in [7, '9', 12.0] %}{{ n is prime ? 'y' : 'n' }}{{ n is multiple of(3) ? '3' }} {% endfor %}",
    /// )]));
    /// env.add_test(TwigTest::typed("prime", |n: i64| {
    ///     n > 1 && (2..n).take_while(|d| d * d <= n).all(|d| n % d != 0)
    /// }))?;
    /// env.add_test(TwigTest::typed("multiple of", |n: i64, of: i64| of != 0 && n % of == 0))?;
    /// assert_eq!(env.render("index", context! {})?, "y n3 n3 ");
    /// # Ok::<(), twig::Error>(())
    /// ```
    pub fn typed<M, F>(name: impl Into<Vec<u8>>, function: F) -> TestBuilder
    where
        M: 'static,
        F: TypedFn<M>,
    {
        TestBuilder {
            name: name.into(),
            signature: Signature::typed(true, F::parameter_types()),
            body: Body::typed(function),
            options: TestOptions::default(),
        }
    }

    /// A test made of a Rust closure that receives the arguments as PHP values: `parameters` are the template
    /// arguments the test takes after the tested value, `function` the implementation, which typically returns a
    /// `bool`. Twig's options are methods of the returned [`TestBuilder`], whose [`build`](TestBuilder::build) makes
    /// the test.
    ///
    /// `function` receives the [`Call`] and the arguments: the tested value, then one value per parameter (the
    /// argument given, else the default); see [`TwigFilter::from_fn`] for the parameters, the binding of the
    /// arguments and the result.
    ///
    /// ```
    /// use twig::extension::TwigTest;
    /// use twig::value::convert;
    /// use twig::{Environment, context, loader::ArrayLoader};
    ///
    /// let env = Environment::new(ArrayLoader::new([(
    ///     "index",
    ///     "{% for word in words %}{{ word is palindrome ? 'y' : 'n' }}{% endfor %}",
    /// )]));
    /// let palindrome = TwigTest::from_fn("palindrome", [], |call, args| {
    ///     let text = convert::to_string(&args[0], call.diagnostics())?;
    ///     Ok(text.iter().eq(text.iter().rev()))
    /// });
    /// env.add_test(palindrome.build())?;
    /// assert_eq!(env.render("index", context! { words => ["level", "twig"] })?, "yn");
    /// # Ok::<(), twig::Error>(())
    /// ```
    pub fn from_fn<R, F>(
        name: impl Into<Vec<u8>>,
        parameters: impl IntoIterator<Item = CallableParameter>,
        function: F,
    ) -> TestBuilder
    where
        R: Into<Value>,
        F: Fn(&mut Call<'_>, &[Value]) -> CallResult<R> + Send + Sync + 'static,
    {
        TestBuilder {
            name: name.into(),
            signature: Signature::untyped(true, parameters.into_iter().collect()),
            body: Body::values(function),
            options: TestOptions::default(),
        }
    }
}

/// Builder methods that switch a boolean option on.
macro_rules! flag_setters {
    ($($(#[$doc:meta])* $flag:ident;)*) => {$(
        $(#[$doc])*
        pub fn $flag(&mut self) -> &mut Self {
            self.options.$flag = true;
            self
        }
    )*};
}

/// The builder methods of every callable type's common options.
macro_rules! common_setters {
    ($node_class:ty, $kind:literal) => {
        /// Names the template parameters and gives them defaults, in order: `params(["text", "times"])`, or
        /// `params([CallableParameter::required("text"), CallableParameter::optional("times", 2)])`. Templates pass
        /// arguments by these names, omitted optional ones take their default (converted like an argument for a
        /// typed closure), and Twig's errors name them (`Value for argument "text" is required`, `Unknown argument
        /// "x"`).
        ///
        /// For a callable made by `typed` the list names the closure's template parameters (after the input of a
        /// filter or test) in order, and the parameters it leaves out keep their names `argN`; a default must be a
        /// value of the parameter's type (`ConstantValue::Null` only for an `Option`). For a callable made by
        /// `from_fn` the list replaces the one given to `from_fn`.
        ///
        /// # Panics
        ///
        /// For a callable made by `typed`, when the list is longer than the closure's template parameters.
        pub fn params<I>(&mut self, parameters: I) -> &mut Self
        where
            I: IntoIterator,
            I::Item: Into<CallableParameter>,
        {
            let parameters = parameters.into_iter().map(Into::into).collect();
            self.signature.set_params(parameters, $kind, &self.name);
            self
        }

        flag_setters! {
            /// Twig's `needs_is_sandboxed` option: Twig passes whether the calling template runs sandboxed, which
            /// the implementation reads with [`Call::is_sandboxed`].
            needs_is_sandboxed;
            /// Twig's `is_variadic` option: the arguments beyond the parameters go to the last parameter, which must
            /// be a [variadic](CallableParameter::variadic) one (or an `array` parameter with the default `[]`).
            is_variadic;
            /// Twig's `always_allowed_in_sandbox` option: allowed in sandboxed templates whatever the security
            /// policy.
            always_allowed_in_sandbox;
        }

        /// Twig's `deprecation_info` option: using the callable reports this deprecation.
        pub fn deprecation_info(&mut self, info: DeprecatedCallableInfo) -> &mut Self {
            self.options.deprecation_info = Some(info);
            self
        }

        /// Twig's `node_class` option: the node class of the calls, for callables that compile differently.
        pub fn node_class(&mut self, node_class: $node_class) -> &mut Self {
            self.options.node_class = node_class;
            self
        }
    };
}

/// The builder methods of the options filters and functions share.
macro_rules! call_setters {
    () => {
        flag_setters! {
            /// Twig's `needs_charset` option: Twig passes the environment's charset, which the implementation reads
            /// with [`Call::charset`].
            needs_charset;
            /// Twig's `needs_environment` option: Twig passes the environment, which the implementation reads with
            /// [`Call::env`].
            needs_environment;
            /// Twig's `needs_context` option: Twig passes the template's context, which the implementation reads
            /// with [`Call::context`] (an empty array without this option).
            needs_context;
        }

        /// Twig's `is_safe` option: the escaping strategies the output is safe for (`["html"]`, or `["all"]`), so
        /// that auto-escaping does not escape it.
        pub fn is_safe<I>(&mut self, strategies: I) -> &mut Self
        where
            I: IntoIterator,
            I::Item: Into<ConstantValue>,
        {
            self.options.is_safe = Some(strategies.into_iter().map(Into::into).collect());
            self
        }

        /// Twig's `is_safe_callback` option: computes the strategies the output is safe for from the arguments of
        /// a call (used when `is_safe` is not set).
        pub fn is_safe_callback(
            &mut self,
            callback: impl Fn(&Arguments) -> Vec<ConstantValue> + Send + Sync + 'static,
        ) -> &mut Self {
            self.options.is_safe_callback = Some(Arc::new(callback));
            self
        }
    };
}

/// Builds a [`TwigFilter`] made of a Rust closure; made by [`TwigFilter::typed`] and [`TwigFilter::from_fn`].
///
/// The methods set Twig's filter options and return the builder, so that they chain;
/// [`build`](FilterBuilder::build) makes the filter (and can be called again for another one). The builder also
/// converts into the filter, so [`Environment::add_filter`](crate::Environment::add_filter) takes it as it is.
#[derive(Clone)]
pub struct FilterBuilder {
    name: Vec<u8>,
    signature: Signature,
    body: Body,
    options: FilterOptions,
}

impl FilterBuilder {
    common_setters!(FilterNodeClass, "filter");
    call_setters!();

    /// Twig's `pre_escape` option: the input is escaped with this strategy (e.g. `html`) before the filter runs,
    /// unless it is already safe for it.
    pub fn pre_escape(&mut self, strategy: impl Into<String>) -> &mut Self {
        self.options.pre_escape = Some(strategy.into());
        self
    }

    /// Twig's `preserves_safety` option: the strategies for which the output is safe when the input is.
    pub fn preserves_safety<I>(&mut self, strategies: I) -> &mut Self
    where
        I: IntoIterator,
        I::Item: Into<ConstantValue>,
    {
        self.options.preserves_safety = Some(strategies.into_iter().map(Into::into).collect());
        self
    }

    /// The options set so far.
    pub fn options(&self) -> &FilterOptions {
        &self.options
    }

    /// The filter.
    pub fn build(&self) -> TwigFilter {
        let o = &self.options;
        let injected = [
            o.needs_charset,
            o.needs_environment,
            o.needs_context,
            o.needs_is_sandboxed,
        ];
        let callable = self.signature.callable(&self.name, injected, &self.body);
        TwigFilter::new(self.name.clone(), Some(callable), self.options.clone())
    }
}

/// Builds a [`TwigFunction`] made of a Rust closure; made by [`TwigFunction::typed`] and [`TwigFunction::from_fn`].
///
/// The methods set Twig's function options and return the builder, so that they chain;
/// [`build`](FunctionBuilder::build) makes the function (and can be called again for another one). The builder also
/// converts into the function, so [`Environment::add_function`](crate::Environment::add_function) takes it as it is.
#[derive(Clone)]
pub struct FunctionBuilder {
    name: Vec<u8>,
    signature: Signature,
    body: Body,
    options: FunctionOptions,
}

impl FunctionBuilder {
    common_setters!(FunctionNodeClass, "function");
    call_setters!();

    /// Twig's `parser_callable` option: builds the node of a call at parse time instead of the node class.
    pub fn parser_callable(
        &mut self,
        parser_callable: impl Fn(&mut Parser<'_>, Arguments, i64) -> Result<Expr>
        + Send
        + Sync
        + 'static,
    ) -> &mut Self {
        self.options.parser_callable = Some(Arc::new(parser_callable));
        self
    }

    /// The options set so far.
    pub fn options(&self) -> &FunctionOptions {
        &self.options
    }

    /// The function.
    pub fn build(&self) -> TwigFunction {
        let o = &self.options;
        let injected = [
            o.needs_charset,
            o.needs_environment,
            o.needs_context,
            o.needs_is_sandboxed,
        ];
        let callable = self.signature.callable(&self.name, injected, &self.body);
        TwigFunction::new(self.name.clone(), Some(callable), self.options.clone())
    }
}

/// Builds a [`TwigTest`] made of a Rust closure; made by [`TwigTest::typed`] and [`TwigTest::from_fn`].
///
/// The methods set Twig's test options and return the builder, so that they chain;
/// [`build`](TestBuilder::build) makes the test (and can be called again for another one). The builder also converts
/// into the test, so [`Environment::add_test`](crate::Environment::add_test) takes it as it is. Tests never receive
/// the charset, the environment or the context (Twig's `TwigTest` ignores those options).
#[derive(Clone)]
pub struct TestBuilder {
    name: Vec<u8>,
    signature: Signature,
    body: Body,
    options: TestOptions,
}

impl TestBuilder {
    common_setters!(TestNodeClass, "test");

    flag_setters! {
        /// Twig's `one_mandatory_argument` option: the test takes exactly one argument, which may be written
        /// without parentheses (like `same as`).
        one_mandatory_argument;
    }

    /// The options set so far.
    pub fn options(&self) -> &TestOptions {
        &self.options
    }

    /// The test.
    pub fn build(&self) -> TwigTest {
        let injected = [false, false, false, self.options.needs_is_sandboxed];
        let callable = self.signature.callable(&self.name, injected, &self.body);
        TwigTest::new(self.name.clone(), Some(callable), self.options.clone())
    }
}

/// `Debug` for the builders and their conversions into the callables they build.
macro_rules! builder_conversions {
    ($($builder:ident => $callable:ident),*) => {$(
        impl fmt::Debug for $builder {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.debug_struct(stringify!($builder))
                    .field("name", &String::from_utf8_lossy(&self.name))
                    .field("parameters", &self.signature.parameters)
                    .finish_non_exhaustive()
            }
        }

        impl From<$builder> for $callable {
            /// The built callable ([`build`]($builder::build)).
            fn from(builder: $builder) -> Self {
                builder.build()
            }
        }

        impl From<&$builder> for $callable {
            /// The built callable ([`build`]($builder::build)).
            fn from(builder: &$builder) -> Self {
                builder.build()
            }
        }

        impl From<&mut $builder> for $callable {
            /// The built callable ([`build`]($builder::build)), for a chain of option methods
            /// (`TwigFilter::typed(..).is_safe(["html"])`).
            fn from(builder: &mut $builder) -> Self {
                builder.build()
            }
        }
    )*};
}

builder_conversions!(
    FilterBuilder => TwigFilter,
    FunctionBuilder => TwigFunction,
    TestBuilder => TwigTest
);

/// The implementation of a callable made of a Rust closure, which `build()` binds to the final parameter list.
#[derive(Clone)]
enum Body {
    /// `from_fn`: the closure receives the bound values.
    Values(Arc<ValuesFn>),
    /// `typed`: the closure receives the values converted to its parameter types.
    Typed(Arc<dyn TypedBody>),
}

type ValuesFn = dyn Fn(&mut Call<'_>, &[Value]) -> CallResult + Send + Sync;

impl Body {
    fn values<R, F>(function: F) -> Self
    where
        R: Into<Value>,
        F: Fn(&mut Call<'_>, &[Value]) -> CallResult<R> + Send + Sync + 'static,
    {
        Body::Values(Arc::new(move |call: &mut Call<'_>, args: &[Value]| {
            function(call, args).map(Into::into)
        }))
    }

    fn typed<M: 'static, F: TypedFn<M>>(function: F) -> Self {
        Body::Typed(typed::body(function))
    }
}

/// The PHP parameters of a callable made of a Rust closure after those Twig injects: the input of a filter or test,
/// then the template parameters.
#[derive(Clone)]
struct Signature {
    /// The input of a filter or test (`value`, see [`input_parameter_name`]).
    input: Option<CallableParameter>,
    /// The template parameters.
    parameters: Vec<CallableParameter>,
    /// For a typed closure: the PHP types of the template parameters (the input's type is applied already).
    types: Option<Vec<DeclaredType<'static>>>,
}

impl Signature {
    /// The parameters of `from_fn`.
    fn untyped(has_input: bool, parameters: Vec<CallableParameter>) -> Self {
        let input =
            has_input.then(|| CallableParameter::required(&input_parameter_name(&parameters)));
        Signature {
            input,
            parameters,
            types: None,
        }
    }

    /// The parameters of a typed closure whose parameters have these types (the input's first for a filter or
    /// test): named `arg1`, `arg2`, ... and marked with what their types tell Twig's reflection (`array`, safe from
    /// string coercion). The input of a filter or test closure without parameters is untyped (and ignored).
    fn typed(has_input: bool, types: Vec<DeclaredType<'static>>) -> Self {
        let mut types = types.into_iter();
        let input_type = if has_input { types.next() } else { None };
        let types: Vec<DeclaredType<'static>> = types.collect();
        let parameters: Vec<CallableParameter> = types
            .iter()
            .enumerate()
            .map(|(i, ty)| {
                typed::apply_type(CallableParameter::required(&format!("arg{}", i + 1)), ty)
            })
            .collect();
        let input = has_input.then(|| {
            let input = CallableParameter::required(&input_parameter_name(&parameters));
            match &input_type {
                Some(ty) => typed::apply_type(input, ty),
                None => input,
            }
        });
        Signature {
            input,
            parameters,
            types: Some(types),
        }
    }

    /// `params()`: names the template parameters of the `kind` (`filter`, ...) `name` and gives them defaults.
    fn set_params(&mut self, parameters: Vec<CallableParameter>, kind: &str, name: &[u8]) {
        match &self.types {
            None => self.parameters = parameters,
            Some(types) => {
                assert!(
                    parameters.len() <= types.len(),
                    "{kind} \"{}\": {} parameters given for a closure with {} template parameters",
                    String::from_utf8_lossy(name),
                    parameters.len(),
                    types.len()
                );
                for ((slot, parameter), ty) in self.parameters.iter_mut().zip(parameters).zip(types)
                {
                    *slot = typed::apply_type(parameter, ty);
                }
            }
        }
        if let Some(input) = &mut self.input {
            input.name = input_parameter_name(&self.parameters);
        }
    }

    /// The PHP callable Twig reflects, with its runtime attached: a closure whose parameters are, in
    /// `CallExpression::compileArguments()`'s order, one for each value Twig injects (`injected`: the charset, the
    /// environment, the context, the sandbox state), one for each `*` of a dynamic `name`, the input of a filter or
    /// test, then the template parameters.
    fn callable(&self, name: &[u8], injected: [bool; 4], body: &Body) -> PhpCallable {
        const INJECTED: [&str; 4] = ["charset", "env", "context", "isSandboxed"];
        let mut parameters: Vec<CallableParameter> = INJECTED
            .into_iter()
            .zip(injected)
            .filter(|&(_, needed)| needed)
            .map(|(name, _)| CallableParameter::required(name))
            .collect();
        let dynamic = name.iter().filter(|&&byte| byte == b'*').count();
        parameters.extend((1..=dynamic).map(|i| CallableParameter::required(&format!("arg{i}"))));
        // PHP's 1-based position of the input (or of the first template parameter of a function), which the
        // messages about typed parameters name
        let first_position = u32::try_from(parameters.len() + 1).unwrap_or(u32::MAX);
        parameters.extend(self.input.iter().cloned());
        parameters.extend_from_slice(&self.parameters);
        let callable = PhpCallable::closure(parameters);
        self.runtime(body, first_position).attach(&callable);
        callable
    }

    /// The runtime: binds the arguments of a call to the input parameter (filters and tests) and the template
    /// parameters as PHP binds the arguments of a closure (`FunctionKind::User`: defaults for omitted optional
    /// parameters, extra positional arguments ignored, a variadic parameter collecting the rest), then calls the
    /// closure with the bound values, converted to its parameter types for a typed closure.
    fn runtime(&self, body: &Body, first_position: u32) -> CallableRuntime {
        let mut parameters: Vec<Param> = Vec::with_capacity(self.parameters.len() + 1);
        parameters.extend(
            self.input
                .iter()
                .map(|input| Param::required(intern(&input.name))),
        );
        parameters.extend(self.parameters.iter().map(binding_parameter));
        match body {
            Body::Values(function) => {
                let function = Arc::clone(function);
                CallableRuntime::new(move |call| {
                    let arguments = call.bind("{closure}", &parameters, FunctionKind::User)?;
                    function(call, &arguments)
                })
            }
            Body::Typed(function) => {
                let function = Arc::clone(function);
                let names: Vec<&'static str> = parameters.iter().map(|p| p.name).collect();
                CallableRuntime::new(move |call| {
                    let arguments = call.bind("{closure}", &parameters, FunctionKind::User)?;
                    function.call(TypedArgs::new(call, arguments, &names, first_position))
                })
            }
        }
    }
}

/// The name of the PHP parameter that receives the input of a filter or test made of a closure: `value`, with `_`
/// appended until no template parameter has the name, so that a named argument only ever reaches a template parameter.
fn input_parameter_name(declared: &[CallableParameter]) -> String {
    let mut name = String::from("value");
    while declared.iter().any(|parameter| parameter.name == name) {
        name.push('_');
    }
    name
}

/// A declared parameter as `CallArgs::bind()` takes it: the default as a value, none for a required or variadic
/// parameter.
fn binding_parameter(parameter: &CallableParameter) -> Param {
    let default = match &parameter.default {
        ParameterDefault::Required => None,
        ParameterDefault::Value(value) => Some(constant_to_value(value)),
        // optional without a default PHP can reflect: only internal functions have such parameters
        ParameterDefault::Optional => (!parameter.variadic).then_some(Value::Null),
    };
    Param {
        name: intern(&parameter.name),
        default,
        variadic: parameter.variadic,
    }
}

/// The PHP value of a constant (a parameter default).
fn constant_to_value(value: &ConstantValue) -> Value {
    match value {
        ConstantValue::Null => Value::Null,
        ConstantValue::Bool(b) => Value::Bool(*b),
        ConstantValue::Int(i) => Value::Int(*i),
        ConstantValue::Float(f) => Value::Float(*f),
        ConstantValue::String(s) => Value::String(PhpString::from(s.as_slice())),
        ConstantValue::Array(items) => {
            let mut array = Array::new();
            for (key, item) in items {
                let key = match key {
                    ConstantKey::Int(i) => ArrayKey::Int(*i),
                    ConstantKey::String(s) => ArrayKey::from_string(PhpString::from(s.as_slice())),
                };
                array.insert(
                    key,
                    crate::value::stack::ensure_sufficient_stack(|| constant_to_value(item)),
                );
            }
            Value::Array(array)
        }
    }
}

/// A parameter name as the `&'static str` that `CallArgs::bind()` takes: each distinct name of a `from_fn` parameter
/// is allocated once and shared by every callable using it.
fn intern(name: &str) -> &'static str {
    static NAMES: LazyLock<Mutex<HashSet<&'static str>>> = LazyLock::new(Mutex::default);
    let mut names = NAMES.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(&interned) = names.get(name) {
        return interned;
    }
    let interned: &'static str = Box::leak(name.into());
    names.insert(interned);
    interned
}

/// The tests node constructors create for themselves (`new TwigTest('true', null, ['always_allowed_in_sandbox' =>
/// true])` in `TrueTest::wrap()`, and the `defined`/`null` tests of `NullCoalesceBinary` and `DefaultFilter`): not
/// the registered core tests, but new instances with a `null` callable and the default node class.
pub(crate) fn internal_test(name: &'static str) -> TwigTest {
    static TRUE: OnceLock<TwigTest> = OnceLock::new();
    static DEFINED: OnceLock<TwigTest> = OnceLock::new();
    static NULL: OnceLock<TwigTest> = OnceLock::new();
    let cell = match name {
        "true" => &TRUE,
        "defined" => &DEFINED,
        _ => &NULL,
    };
    cell.get_or_init(|| {
        TwigTest::new(
            name,
            None,
            TestOptions {
                always_allowed_in_sandbox: true,
                ..Default::default()
            },
        )
    })
    .clone()
}

/// A dummy callable returning `''`, used for unknown callables while parsing a discarded `guard` branch
/// (`new TwigFilter($name, static fn () => '')`).
pub(crate) fn dummy_filter(name: &[u8]) -> TwigFilter {
    TwigFilter::new(
        name,
        Some(PhpCallable::closure(Vec::new())),
        FilterOptions::default(),
    )
}

/// See [`dummy_filter`].
pub(crate) fn dummy_function(name: &[u8]) -> TwigFunction {
    TwigFunction::new(
        name,
        Some(PhpCallable::closure(Vec::new())),
        FunctionOptions::default(),
    )
}

/// See [`dummy_filter`].
pub(crate) fn dummy_test(name: &[u8]) -> TwigTest {
    TwigTest::new(
        name,
        Some(PhpCallable::closure(Vec::new())),
        TestOptions::default(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_deprecations_like_deprecated_callable_info() {
        let info = DeprecatedCallableInfo {
            alt_name: Some("new".into()),
            alt_package: Some("acme/new".into()),
            alt_version: Some("3.0".into()),
            ..DeprecatedCallableInfo::new("acme/pkg", "2.0")
        };
        assert_eq!(
            info.deprecation("filter", b"old2", Some("some/path.twig"), Some(1))
                .to_string(),
            "Since acme/pkg 2.0: Twig Filter \"old2\" is deprecated; use \"new\" from the \"acme/new\" package \
             (available since version 3.0) instead in some/path.twig at line 1."
        );
        let info = DeprecatedCallableInfo::new("", "");
        assert_eq!(
            info.deprecation("filter", b"old", Some("index"), Some(0))
                .to_string(),
            "Twig Filter \"old\" is deprecated in index."
        );
    }

    #[test]
    fn counts_required_parameters() {
        let callable = PhpCallable::function(
            "range",
            vec![
                CallableParameter::required("start"),
                CallableParameter::required("end"),
                CallableParameter::optional("step", ConstantValue::Int(1)),
            ],
        );
        assert_eq!(callable.number_of_required_parameters(), 2);
        assert_eq!(callable.reflection_name(), "range");
        let filter = TwigFilter::new(
            "upper",
            None,
            FilterOptions {
                needs_charset: true,
                ..Default::default()
            },
        );
        assert_eq!(filter.minimal_number_of_required_arguments(), 2);
        assert_eq!(filter.to_string(), "Twig\\TwigFilter(upper)");
    }
}
