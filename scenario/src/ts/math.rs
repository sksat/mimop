use rquickjs::function::{Func, Rest};
use rquickjs::{Ctx, Result};

const UNARY: &[&str] = &[
    "sin", "cos", "tan", "asin", "acos", "atan", "sinh", "cosh", "tanh", "asinh", "acosh", "atanh",
    "exp", "expm1", "log", "log1p", "log10", "log2", "cbrt",
];
const BINARY: &[&str] = &["atan2", "pow", "hypot"];

fn calculate(name: &str, args: &[f64]) -> f64 {
    let x = args.first().copied().unwrap_or(f64::NAN);
    let y = args.get(1).copied().unwrap_or(f64::NAN);
    match name {
        "sin" => libm::sin(x),
        "cos" => libm::cos(x),
        "tan" => libm::tan(x),
        "asin" => libm::asin(x),
        "acos" => libm::acos(x),
        "atan" => libm::atan(x),
        "atan2" => libm::atan2(x, y),
        "sinh" => libm::sinh(x),
        "cosh" => libm::cosh(x),
        "tanh" => libm::tanh(x),
        "asinh" => libm::asinh(x),
        "acosh" => libm::acosh(x),
        "atanh" => libm::atanh(x),
        "exp" => libm::exp(x),
        "expm1" => libm::expm1(x),
        "log" => libm::log(x),
        "log1p" => libm::log1p(x),
        "log10" => libm::log10(x),
        "log2" => libm::log2(x),
        "cbrt" => libm::cbrt(x),
        "hypot" => {
            if args.iter().any(|v| v.is_infinite()) {
                f64::INFINITY
            } else if args.iter().any(|v| v.is_nan()) {
                f64::NAN
            } else {
                args.iter().fold(0.0, |acc, &v| libm::hypot(acc, v))
            }
        }
        "pow" => {
            // ECMAScript Number::exponentiate takes these branches before libm.
            // QuickJS's ** operator still uses its internal C pow path.
            if y.is_nan() || (x.abs() == 1.0 && y.is_infinite()) {
                f64::NAN
            } else if y == 0.0 {
                1.0
            } else {
                libm::pow(x, y)
            }
        }
        _ => unreachable!("installed Math function"),
    }
}

pub(super) fn install(ctx: &Ctx<'_>) -> Result<()> {
    let globals = ctx.globals();
    globals.set(
        "__math_dispatch",
        Func::new(|name: String, args: Rest<f64>| calculate(&name, &args.0)),
    )?;
    let mut js = String::from(
        "(function () { const dispatch = globalThis.__math_dispatch; delete globalThis.__math_dispatch;\n",
    );
    for &name in UNARY.iter().chain(BINARY) {
        let params = if BINARY.contains(&name) { "x, y" } else { "x" };
        // A method definition, like the built-ins, has no `prototype` and is
        // not a constructor. Unary plus follows ToNumber, including BigInt rejection and observable
        // valueOf calls in left-to-right argument order.
        let bound = if name == "hypot" {
            "arguments.length"
        } else if BINARY.contains(&name) {
            "arguments.length < 2 ? arguments.length : 2"
        } else {
            "arguments.length < 1 ? arguments.length : 1"
        };
        js.push_str(&format!(
            "{{ const old = Object.getOwnPropertyDescriptor(Math, '{name}'); Object.defineProperty(Math, '{name}', {{ ...old, value: ({{ {name}({params}) {{ const values = []; for (let i = 0; i < ({bound}); ++i) values.push(+arguments[i]); return dispatch('{name}', ...values); }} }}).{name} }}); }}\n"
        ));
    }
    js.push_str("})()");
    ctx.eval::<(), _>(js)?;
    Ok(())
}
