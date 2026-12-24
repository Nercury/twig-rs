//! Arrow functions: PHP closures that snapshot the context and the macros where they are created.

use std::sync::Arc;

use crate::value::object::{CallArgs, Closure};
use crate::value::{Array, ArrayKey, Diagnostics, PhpError, PhpResult, PhpString, Value};

use super::exception::Exception;
use super::frame::Frame;
use super::interp::{arrow_params, run_unit};
use super::output::Output;
use super::state::VmState;
use crate::lltl::{Program, UnitId};
use crate::runtime::Template;

/// What an arrow-function closure captured at creation: `function (...) use ($context, $macros) { ... }` defined in
/// the method of `template` (its `$this`).
struct ArrowData {
    program: Arc<Program>,
    unit: UnitId,
    context: Array,
    macros: Array,
    template: Arc<Template>,
}

/// Twig: `ArrowFunctionExpression::compile()`: a `Closure` object whose call runs the arrow unit with a copy of the
/// creation context in which the parameters are assigned.
pub(crate) fn make_arrow(
    program: &Arc<Program>,
    unit: UnitId,
    context: Array,
    macros: Array,
    template: Arc<Template>,
) -> Value {
    let data = Arc::new(ArrowData {
        program: Arc::clone(program),
        unit,
        context,
        macros,
        template,
    });
    let closure = Closure::named(
        "{closure}",
        move |args: CallArgs, diag: &mut dyn Diagnostics| -> PhpResult<Value> {
            let Some(host) = diag.host() else {
                return Err(not_rendering());
            };
            let Some(state) = host.downcast_mut::<VmState>() else {
                return Err(not_rendering());
            };
            call_arrow(state, &data, args).map_err(Exception::into_php_error)
        },
    );
    Value::Object(closure.into_ref())
}

fn not_rendering() -> PhpError {
    PhpError::error("A Twig arrow function can only be called while a template is rendering.")
}

/// Calls an arrow function: PHP binds the arguments to the parameters `$__name__` (a userland function: missing
/// arguments throw, extra ones are ignored), then the body runs on a copy of the captured context with
/// `$context["name"] = $__name__` for each parameter.
fn call_arrow(state: &mut VmState, data: &ArrowData, args: CallArgs) -> Result<Value, Exception> {
    let params = arrow_params(&data.program, data.unit);
    if args.named.is_empty() && args.positional.len() >= params.len() {
        // every parameter has its positional argument
        let mut context = data.context.clone();
        for (param, value) in params.iter().zip(args.positional) {
            context.insert_sym(param, value);
        }
        return run_arrow(state, data, context);
    }
    let mut values: Vec<Option<Value>> = vec![None; params.len()];
    for (i, value) in args.positional.into_iter().enumerate() {
        if let Some(slot) = values.get_mut(i) {
            *slot = Some(value);
        }
    }
    for (name, value) in args.named {
        let position = params.iter().position(|param| {
            let mut php_name = b"__".to_vec();
            php_name.extend_from_slice(param.as_bytes());
            php_name.extend_from_slice(b"__");
            php_name == name.as_bytes()
        });
        match position {
            Some(i) if values[i].is_none() => values[i] = Some(value),
            Some(_) => {
                return Err(PhpError::error(PhpString::concat(&[
                    b"Named parameter $",
                    name.as_bytes(),
                    b" overwrites previous argument",
                ]))
                .into());
            }
            None => {
                return Err(PhpError::error(PhpString::concat(&[
                    b"Unknown named parameter $",
                    name.as_bytes(),
                ]))
                .into());
            }
        }
    }
    let passed = values.iter().filter(|v| v.is_some()).count();
    if passed < params.len() {
        // PHP names the closure after the compiled template class and adds the calling file and line, which have no
        // equivalent here (reference/deviations.md).
        let mut exception: Exception = PhpError::argument_count_error(format!(
            "Too few arguments to function {{closure}}(), {passed} passed and exactly {} expected",
            params.len()
        ))
        .into();
        // `zend_missing_arg_error()` is raised by the RECV opcodes of the closure, on the line of `function (` (the
        // unit's first instruction, `Instr::Recv`), which Error::guess() maps to the arrow's marker
        if state.enter(&data.program, data.unit).is_ok() {
            state.set_ip(0);
            exception.set_trace(state.trace());
            state.leave();
        }
        return Err(exception);
    }
    let mut context = data.context.clone();
    for (param, value) in params.iter().zip(values) {
        context.insert(
            ArrayKey::from_string(param.clone()),
            value.unwrap_or_default(),
        );
    }
    run_arrow(state, data, context)
}

/// Runs the body of an arrow function on its context (the captured one with the parameters assigned).
fn run_arrow(state: &mut VmState, data: &ArrowData, context: Array) -> Result<Value, Exception> {
    let mut frame = Frame::arrow(context, Arc::clone(&data.template), data.macros.clone());
    let mut out = Output::detached();
    run_unit(state, &mut out, &mut frame, &data.program, data.unit)
}

/// Calls a callable value from an operator runtime (`$arrow($v, $k)` in `CoreExtension::arraySome()`), as the code
/// of a Twig method does: `ZEND_INIT_DYNAMIC_CALL` then the call, with the callables runtime's port of both
/// ([`crate::extension::runtime::callables::invoke`], also behind the filters' `Call::invoke()`).
///
/// # Errors
///
/// PHP's errors for values that are not callable (`Value of type bool is not callable`, `Class "X" not found`,
/// `Array callback must have exactly two elements`, ...) and what the callable throws.
pub(crate) fn invoke_value(
    state: &mut VmState,
    callable: &Value,
    args: Vec<Value>,
) -> Result<Value, Exception> {
    crate::extension::runtime::callables::invoke(state, callable, args)
}
