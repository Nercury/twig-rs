Extending Twig: filters, functions and tests made of Rust closures, extensions, tags and node classes.

Most programs need only the first section: a typed closure is a filter, a function or a test.
`examples/symfony_shims.rs` uses typed functions to provide Symfony's `path()`, `asset()` and `|trans`
(see [whats_included](crate::guide::whats_included)).

# Filters, functions and tests

[`TwigFilter::typed`], [`TwigFunction::typed`] and [`TwigTest::typed`] make a callable of a Rust closure. Register
it with [`Environment::add_filter`], [`add_function`](crate::Environment::add_function) or
[`add_test`](crate::Environment::add_test), or return it from an extension, before the first template is loaded.

Each parameter type stands for a PHP parameter type: `String` for `string`, `i64` for `int`, `f64` for `float`,
`bool`, [`Array`] (or `Vec<Value>`) for `array`, `Option<T>` for `?T` and [`Value`] for an untyped parameter
([`TypedArg`](crate::extension::TypedArg) has the table). The first parameter of a filter or a test receives its input,
the others the template's arguments, converted as PHP converts the arguments of a closure with these types: `'3'`
becomes `3` for an `int`, `2.5` becomes `2` with PHP's deprecation, and an array passed for a `string` throws PHP's
`TypeError`. The closure returns a string, a number, a `bool`, an `Option`, a `Vec`, a [`Value`] (such as
[`Markup::html`]), or a `Result` whose error is the exception the template sees
([`TypedReturn`](crate::extension::TypedReturn)).

The parameters behave like those of a PHP closure: templates pass arguments by position or by name, omitted ones
take their default, and unknown or missing ones fail at compile time with Twig's messages. They are named `arg1`,
`arg2`, ... until `params([...])` names them and gives them defaults. Twig's options are the other builder methods
(`is_safe`, `pre_escape`, `needs_context`, `needs_environment`, `is_variadic`, `deprecation_info`, ...). A closure
whose first parameter is `&mut Call<'_>` gets the [`Call`](crate::extension::Call): the context of a `needs_context`
callable, the environment, the charset, the PHP diagnostics.

```
use twig::extension::Call;
use twig::{ArrayLoader, CallableParameter, Environment, TwigFilter, TwigFunction, TwigTest, Value, context};

let env = Environment::new(ArrayLoader::new([
    (
        "index",
        "{{ name|shout(times: 3) }} {{ greet('Bob') }} {{ 7 is prime ? 'prime' }} {{ 'bye'|polite }}",
    ),
    ("error", "{{ [1, 2]|shout }}"),
]));
env.add_filter(
    TwigFilter::typed("shout", |s: String, times: i64| {
        s.to_uppercase() + &"!".repeat(usize::try_from(times).unwrap_or(0))
    })
    .params([CallableParameter::optional("times", 1)]),
)?;
env.add_function(TwigFunction::typed("greet", |name: String| format!("Hello {name}")).params(["name"]))?;
env.add_test(TwigTest::typed("prime", |n: i64| {
    n > 1 && (2..n).take_while(|d| d * d <= n).all(|d| n % d != 0)
}))?;
// the `Call` first: the context of a `needs_context` filter
env.add_filter(
    TwigFilter::typed("polite", |call: &mut Call<'_>, text: String| {
        let name = call.context().get_str(b"name").and_then(Value::as_str).map(ToString::to_string);
        format!("{text}, {}", name.unwrap_or_default())
    })
    .needs_context(),
)?;
assert_eq!(env.render("index", context! { name => "hey" })?, "HEY!!! Hello Bob prime bye, hey");
assert_eq!(
    env.render("error", context! {}).unwrap_err().message(),
    "An exception has been thrown during the rendering of a template (\"{closure}(): Argument #1 ($value) must be \
     of type string, array given\") in \"error\" at line 1.",
);
# Ok::<(), twig::Error>(())
```

A function that renders another template, or needs the environment for something else, asks its call for it. It must
not hold a clone of the environment it is registered on: the two would keep each other alive, and a program that makes
an environment per request or per test would never free one.

```
use std::sync::Arc;
use twig::extension::Call;
use twig::{ArrayLoader, Environment, TwigFunction, context};

let used = Arc::new(());
let held = Arc::clone(&used);
let env = Environment::new(ArrayLoader::new([
    ("index", "{{ widget('Ada') }}"),
    ("widget", "<b>{{ name }}</b>"),
]));
env.add_function(
    TwigFunction::typed("widget", move |call: &mut Call<'_>, name: String| {
        let _ = &held;
        call.env().render("widget", context! { name => name })
    })
    .needs_environment()
    .is_safe(["html"]),
)?;
assert_eq!(env.render("index", context! {})?, "<b>Ada</b>");
// the function goes with its environment
drop(env);
assert_eq!(Arc::strong_count(&used), 1);
# Ok::<(), twig::Error>(())
```

[`TwigFilter::from_fn`], [`TwigFunction::from_fn`] and [`TwigTest::from_fn`] give full control: their closure
receives the [`Call`](crate::extension::Call) and the arguments as PHP values (`&[Value]`, one per parameter of the list
given to `from_fn`) and converts them itself, with the functions of [`value::convert`] and the call's
diagnostics:

```
use twig::value::convert;
use twig::{ArrayLoader, Environment, TwigFilter, Value, context};

let env = Environment::new(ArrayLoader::new([("index", "{{ [1, 2, 3]|size }} {{ 'abc'|size }}")]));
env.add_filter(TwigFilter::from_fn("size", [], |call, args| {
    Ok(match &args[0] {
        Value::Array(array) => array.len(),
        other => convert::to_string(other, call.diagnostics())?.len(),
    })
}))?;
assert_eq!(env.render("index", context! {})?, "3 3");
# Ok::<(), twig::Error>(())
```

[`TwigFilter::typed`] and [`TwigFilter::from_fn`] detail the conversions and the binding of arguments;
`examples/custom_filter.rs` has filters with defaults, HTML output and the template context. The lower-level
[`extension::runtime`] API attaches an implementation to a PHP callable described explicitly.

# Extensions

An [`Extension`] packages filters, functions, tests, tags, node visitors, operators and
globals, registered at once with [`Environment::add_extension`] (which takes the extension, or an `Arc` of it to
keep a handle). Every method but `as_any` has a default, so an extension implements only what it contributes:

```
use std::any::Any;
use twig::{Array, ArrayLoader, Environment, Extension, TwigFilter, context};

struct SiteExtension;

impl Extension for SiteExtension {
    fn filters(&self) -> Vec<TwigFilter> {
        let reverse_words = TwigFilter::typed("reverse_words", |text: String| {
            text.split(' ').rev().collect::<Vec<_>>().join(" ")
        });
        vec![reverse_words.build()]
    }

    fn globals(&self) -> Option<Array> {
        Some(context! { site => "Example" })
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

let env = Environment::new(ArrayLoader::new([("index", "{{ site }}: {{ 'a b c'|reverse_words }}")]));
env.add_extension(SiteExtension)?;
assert_eq!(env.render("index", Array::new())?, "Example: c b a");
# Ok::<(), twig::Error>(())
```

Extensions are keyed by their [`class_name`](crate::extension::Extension::class_name) (by default the Rust type name):
an extension is registered once, and [`Environment::runtime`] finds it again.

# Tags

A tag is a [`TokenParser`](crate::token_parser::TokenParser). When the parser meets `{% name`, it hands the token
stream, positioned after the name, to the token parser registered for `name`; the token parser consumes the rest
of the tag (and, for a tag with a body, everything up to its end tag) and returns a node. The simplest node is made
of the core node types, built with the constructors of [`ast::Node`] and [`ast::Expr`] (`Node::print`, `Node::if_`,
`Node::set`, `Expr::binary`, `Expr::filter`, ...): the node visitors (escaping, sandbox, optimizer) and the
compiler handle it like Twig's own tags.

```
use std::sync::Arc;
use twig::ast::{BinaryOp, Expr, Node};
use twig::extension::TokenParser;
use twig::lexer::{Token, TokenType};
use twig::parser::Parser;
use twig::{ArrayLoader, Environment, context};

/// `{% greet expr %}` prints `{{ 'Hello ' ~ expr ~ '!' }}`.
struct GreetTokenParser;

impl TokenParser for GreetTokenParser {
    fn tag(&self) -> &str {
        "greet"
    }

    fn parse(&self, parser: &mut Parser<'_>, token: &Token) -> twig::Result<Option<Node>> {
        let line = token.line();
        let name = parser.parse_expression(0)?;
        parser.stream_mut().expect(TokenType::BlockEnd, None, None)?;
        let hello = Expr::binary(BinaryOp::Concat, Expr::constant("Hello ", line), name, line)?;
        let greeting = Expr::binary(BinaryOp::Concat, hello, Expr::constant("!", line), line)?;
        Ok(Some(Node::print(greeting, line)))
    }
}

let env = Environment::new(ArrayLoader::new([("index", "{% greet user %}")]));
env.add_token_parser(Arc::new(GreetTokenParser))?;
// printed like `{{ }}`, so auto-escaped
assert_eq!(env.render("index", context! { user => "<you>" })?, "Hello &lt;you&gt;!");
# Ok::<(), twig::Error>(())
```

For a body, [`Parser::subparse`](crate::parser::Parser::subparse) parses up to the end tag; `examples/extension.rs` has
an `{% unless %}...{% else %}...{% endunless %}` tag made of core nodes, registered by an extension.

# Node classes

A tag that the core nodes cannot express gets a node class of its own, as in Twig, where a subclass of `Node`
writes PHP in its `compile()` method. In twig-rs a node class implements [`CustomNode`](crate::ast::CustomNode) (an
expression class [`CustomExpr`](crate::ast::CustomExpr)); a token parser returns such a node with
[`Node::custom`](crate::ast::Node::custom). The class lists its children, through which the node visitors see the
expressions and bodies it holds, and its [`compile`](crate::ast::CustomNode::compile) method writes the node's code with
a [`Compiler`](crate::lltl::Compiler): the code of its children ([`subcompile`](crate::lltl::Compiler::subcompile),
[`subcompile_expr`](crate::lltl::Compiler::subcompile_expr)), output, reads and writes of the context, jumps, calls of
filters, functions and tests and of Rust closures ([`NodeRuntime`](crate::lltl::NodeRuntime)), and line markers
([`add_debug_info`](crate::lltl::Compiler::add_debug_info), Twig's `addDebugInfo()`, which attributes the errors raised
afterwards to the node's line). The code works on the operand stack of the virtual machine; the compiler checks it
as it is written (values taken only from what the node pushed, jumps that land where the stack has the height it
had, a statement that leaves the stack as it found it), so a node class cannot leave the machine in a state the core
nodes never produce.

The `{% unless %}` tag as a node class: the counterpart of Twig's

```php
public function compile(Compiler $compiler): void
{
    $compiler->addDebugInfo($this)->write('if (!(')->subcompile($this->getNode('condition'))->raw(")) {\n")
        ->indent()->subcompile($this->getNode('body'))->outdent();
    if ($this->hasNode('else')) {
        $compiler->write("} else {\n")->indent()->subcompile($this->getNode('else'))->outdent();
    }
    $compiler->write("}\n");
}
```

```
use std::any::Any;
use std::sync::Arc;
use twig::ast::{ChildKey, CustomNode, Expr, Node, NodeMut, NodeRef};
use twig::extension::TokenParser;
use twig::lexer::{Token, TokenType};
use twig::lltl::Compiler;
use twig::parser::{EndTagTest, Parser};
use twig::{ArrayLoader, Environment, EnvironmentOptions, context};

/// `{% unless condition %}...{% else %}...{% endunless %}`.
#[derive(Debug, Clone, PartialEq)]
struct UnlessNode {
    condition: Expr,
    body: Node,
    otherwise: Option<Node>,
    line: i64,
}

impl CustomNode for UnlessNode {
    fn class_name(&self) -> &str {
        "App\\Node\\UnlessNode"
    }

    /// Twig's `getNodes()`: what the visitors walk (escaping the prints of the body, the sandbox's checks, ...).
    fn children(&self) -> Vec<(ChildKey<'_>, NodeRef<'_>)> {
        let mut children = vec![
            (ChildKey::Name("condition"), NodeRef::Expr(&self.condition)),
            (ChildKey::Name("body"), NodeRef::Node(&self.body)),
        ];
        children.extend(self.otherwise.as_ref().map(|node| (ChildKey::Name("else"), NodeRef::Node(node))));
        children
    }

    fn children_mut(&mut self) -> Vec<(ChildKey<'_>, NodeMut<'_>)> {
        let mut children = vec![
            (ChildKey::Name("condition"), NodeMut::Expr(&mut self.condition)),
            (ChildKey::Name("body"), NodeMut::Node(&mut self.body)),
        ];
        children.extend(self.otherwise.as_mut().map(|node| (ChildKey::Name("else"), NodeMut::Node(node))));
        children
    }

    fn compile<'t>(&'t self, compiler: &mut Compiler<'t, '_>) -> twig::Result<()> {
        compiler.add_debug_info(self.line);
        compiler.subcompile_expr(&self.condition)?; // pushes the value of the condition
        let otherwise = compiler.jump_if_true()?; // pops it
        compiler.subcompile(&self.body)?;
        if let Some(else_body) = &self.otherwise {
            let end = compiler.jump();
            compiler.bind(otherwise)?;
            compiler.subcompile(else_body)?;
            compiler.bind(end)
        } else {
            compiler.bind(otherwise)
        }
    }

    // the plumbing every node class has
    fn clone_box(&self) -> Box<dyn CustomNode> {
        Box::new(self.clone())
    }

    fn eq_dyn(&self, other: &dyn CustomNode) -> bool {
        other.as_any().downcast_ref::<Self>() == Some(self)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

struct UnlessTokenParser;

impl TokenParser for UnlessTokenParser {
    fn tag(&self) -> &str {
        "unless"
    }

    fn parse(&self, parser: &mut Parser<'_>, token: &Token) -> twig::Result<Option<Node>> {
        let line = token.line();
        let condition = parser.parse_expression(0)?;
        parser.stream_mut().expect(TokenType::BlockEnd, None, None)?;
        let fork = |token: &Token| token.test_value(TokenType::Name, &["else", "endunless"]);
        let body = parser.subparse(Some(&EndTagTest { tag: Some("unless"), test: &fork }), false)?;
        let mut otherwise = None;
        if parser.stream_mut().next()?.test_value(TokenType::Name, "else") {
            parser.stream_mut().expect(TokenType::BlockEnd, None, None)?;
            let end = |token: &Token| token.test_value(TokenType::Name, "endunless");
            otherwise = Some(parser.subparse(Some(&EndTagTest { tag: Some("unless"), test: &end }), true)?);
        }
        parser.stream_mut().expect(TokenType::BlockEnd, None, None)?;
        Ok(Some(Node::custom(UnlessNode { condition, body, otherwise, line }, line)))
    }
}

let options = EnvironmentOptions { strict_variables: true, ..Default::default() };
let env = Environment::with_options(
    ArrayLoader::new([
        ("index", "{% for user in users %}{% unless user.admin %}{{ user.name }}{% else %}*{% endunless %} {% endfor %}"),
        ("broken", "{% unless ready %}\n{{ missing }}\n{% endunless %}"),
    ]),
    options,
);
env.add_token_parser(Arc::new(UnlessTokenParser))?;
let users = vec![context! { name => "<ann>", admin => false }, context! { name => "bob", admin => true }];
// the print of the body is escaped like any other
assert_eq!(env.render("index", context! { users })?, "&lt;ann&gt; * ");
// errors are attributed to template lines as Twig attributes them
let error = env.render("broken", context! { ready => false }).unwrap_err();
assert_eq!(error.to_string(), "Variable \"missing\" does not exist in \"broken\" at line 2.");
# Ok::<(), twig::Error>(())
```

An expression class leaves its value on the stack. The node visitors treat it by the PHP class it stands for: a
class extending `FilterExpression`, `FunctionExpression` or `TestExpression` returns its callable from
[`callable`](crate::ast::CustomExpr::callable), so that the escaper knows what it is safe for and the sandbox checks the
callable against the policy and wraps its arguments; one implementing `OperatorEscapeInterface` names its operands
([`operand_names_to_escape`](crate::ast::CustomExpr::operand_names_to_escape)); anything else is escaped as a whole and
left alone by the sandbox, unless it lists the children it converts to strings
([`string_coerced_child_names`](crate::ast::CustomExpr::string_coerced_child_names)). The node class of a function, a
filter or a test is its `node_class` option ([`FunctionNodeClass::Custom`](crate::extension::FunctionNodeClass::Custom),
...). A node class does work at compile time that a callable does on every call; a function whose literal
argument is folded while compiling, called through a [`NodeRuntime`](crate::lltl::NodeRuntime) otherwise:

```
use std::any::Any;
use std::sync::{Arc, LazyLock};
use twig::ast::{ArgumentKey, Arguments, ChildKey, ConstantValue, CustomExpr, Expr, NodeMut, NodeRef};
use twig::extension::{FunctionNodeClass, FunctionNodeFactory, FunctionOptions, TwigCallable, TwigFunction};
use twig::lltl::{Compiler, NodeRuntime};
use twig::value::{Value, convert};
use twig::{ArrayLoader, Environment, Error, context};

fn initials(name: &[u8]) -> Vec<u8> {
    name.split(|&b| b == b' ').filter_map(|word| word.first()).map(u8::to_ascii_uppercase).collect()
}

/// The runtime of the dynamic calls.
static INITIALS: LazyLock<NodeRuntime> = LazyLock::new(|| {
    NodeRuntime::new(|call| {
        let name = call.arg(0).cloned().unwrap_or_default();
        let name = convert::to_string(&name, call.diagnostics())?;
        Ok(Value::from(initials(name.as_bytes())))
    })
});

/// `{{ initials(name) }}`: Twig's `class InitialsFunction extends FunctionExpression`.
#[derive(Debug, Clone, PartialEq)]
struct InitialsFunction {
    function: TwigFunction,
    arguments: Arguments,
    line: i64,
}

impl CustomExpr for InitialsFunction {
    fn class_name(&self) -> &str {
        "App\\Node\\InitialsFunction"
    }

    fn children(&self) -> Vec<(ChildKey<'_>, NodeRef<'_>)> {
        vec![(ChildKey::Name("arguments"), NodeRef::Arguments(&self.arguments))]
    }

    fn children_mut(&mut self) -> Vec<(ChildKey<'_>, NodeMut<'_>)> {
        vec![(ChildKey::Name("arguments"), NodeMut::Arguments(&mut self.arguments))]
    }

    /// A `FunctionExpression`: escaped unless the function is safe, checked by the sandbox like a call.
    fn callable(&self) -> Option<TwigCallable> {
        Some(TwigCallable::Function(self.function.clone()))
    }

    fn compile<'t>(&'t self, compiler: &mut Compiler<'t, '_>) -> twig::Result<()> {
        let Some(name) = self.arguments.get(&ArgumentKey::Index(0)) else {
            return Err(Error::syntax("The \"initials\" function needs a name.").with_line(self.line));
        };
        match name.as_constant() {
            // a literal: computed once, while compiling
            Some(ConstantValue::String(name)) => compiler.constant(initials(name)),
            _ => compiler.call_runtime(&INITIALS, |compiler| compiler.subcompile_expr(name))?,
        }
        Ok(())
    }

    // the plumbing every node class has
    fn clone_box(&self) -> Box<dyn CustomExpr> {
        Box::new(self.clone())
    }

    fn eq_dyn(&self, other: &dyn CustomExpr) -> bool {
        other.as_any().downcast_ref::<Self>() == Some(self)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// The `node_class` of the function: `new InitialsFunction($function, $arguments, $lineno)`.
struct InitialsClass;

impl FunctionNodeFactory for InitialsClass {
    fn class_name(&self) -> &str {
        "App\\Node\\InitialsFunction"
    }

    fn create(&self, function: TwigFunction, arguments: Arguments, line: i64) -> twig::Result<Expr> {
        Ok(Expr::custom(InitialsFunction { function, arguments, line }, line))
    }
}

let env = Environment::new(ArrayLoader::new([("index", "{{ initials('fabien potencier') }}, {{ initials(name) }}")]));
let node_class = FunctionNodeClass::Custom(Arc::new(InitialsClass));
env.add_function(TwigFunction::new("initials", None, FunctionOptions { node_class, ..Default::default() }))?;
assert_eq!(env.render("index", context! { name => "<b> <i>" })?, "FP, &lt;&lt;");
# Ok::<(), twig::Error>(())
```

As in Twig, the visitors know a node class by what it declares and by its children: what its code prints is not
escaped (an expression to escape is printed through a [`Node::print`](crate::ast::Node::print) child), and the optimizer
keeps the `loop` variable of a loop for a `ContextVariable` child that reads it, not for a
[`load_name`](crate::lltl::Compiler::load_name) of `loop`. `examples/custom_node.rs` has a `{% cache %}` tag whose
runtime keeps rendered fragments between renders.

[`Array`]: crate::Array
[`Environment::add_extension`]: crate::Environment::add_extension
[`Environment::add_filter`]: crate::Environment::add_filter
[`Environment::runtime`]: crate::Environment::runtime
[`Extension`]: crate::Extension
[`Markup::html`]: crate::Markup::html
[`TwigFilter::from_fn`]: crate::TwigFilter::from_fn
[`TwigFilter::typed`]: crate::TwigFilter::typed
[`TwigFunction::from_fn`]: crate::TwigFunction::from_fn
[`TwigFunction::typed`]: crate::TwigFunction::typed
[`TwigTest::from_fn`]: crate::TwigTest::from_fn
[`TwigTest::typed`]: crate::TwigTest::typed
[`Value`]: crate::Value
[`ast::Expr`]: crate::ast::Expr
[`ast::Node`]: crate::ast::Node
[`extension::runtime`]: crate::extension::runtime
[`value::convert`]: crate::value::convert
