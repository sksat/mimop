#![cfg(feature = "ts")]
use essiun_scenario::ts::compile;

#[test]
fn strips_types_and_keeps_default_entry() {
    let source = r#"import type { Scenario } from 'essiun-scenario';
interface X { n: number }; type Y = X;
export default async function (s: Scenario<'pico'>) { const f = <T>(v: T) => v; const x = f(1 as number) satisfies number; return x!; }"#;
    let js = compile(source, "test.ts").unwrap().js;
    assert!(
        !js.contains("interface X") && !js.contains("satisfies") && !js.contains("import type"),
        "{js}"
    );
    assert!(js.contains("__scenario_main"), "{js}");
}

#[test]
fn rejects_runtime_modules_and_ts_runtime_constructs() {
    for source in [
        "import x from 'x'; export default async s => x;",
        "enum E { A }; export default async s => {};",
        "namespace N { export const x = 1 }; export default async s => {};",
        "@dec class X {}; export default async s => {};",
        "export default async s => <div/>;",
    ] {
        assert!(compile(source, "bad.ts").is_err(), "accepted {source}");
    }
}

#[test]
fn syntax_error_has_source_position() {
    let e = compile("\nexport default async function ( {", "bad.ts").unwrap_err();
    assert!(e.diagnostics.iter().any(|d| d.line >= 2 && d.column > 0));
}
#[test]
fn elides_type_only_bindings_and_accepts_arrow() {
    let js=compile("import { Scenario } from 'essiun-scenario'; export default async (s: Scenario<'pico'>) => { return 1; };", "arrow.ts").unwrap().js;
    assert!(!js.contains("import"), "{js}");
    assert!(js.contains("__scenario_main"));
}
#[test]
fn dynamic_import_is_rejected() {
    assert!(compile("export default async s => import('x')", "dynamic.ts").is_err());
}
#[test]
fn default_rewrite_ignores_string_contents() {
    let js = compile(
        "const text = 'export default '; export default async s => text;",
        "strings.ts",
    )
    .unwrap()
    .js;
    assert!(
        js.contains("'export default '") || js.contains("\"export default \""),
        "{js}"
    );
    assert!(js.contains("globalThis.__scenario_main = async"), "{js}");
}
#[test]
fn type_only_namespace_is_elided() {
    let js = compile(
        "namespace N { export interface T { x: number } } export default async s => {};",
        "types.ts",
    )
    .unwrap()
    .js;
    assert!(
        !js.contains("namespace") && !js.contains("interface"),
        "{js}"
    );
}

#[test]
fn devices_literals() {
    for decl in [
        "devices: DeviceSpec[] = ['a', `b`]",
        "devices = ['a','b'] as const",
        "devices = ['a','b'] satisfies DeviceSpec[]",
    ] {
        let script = compile(
            &format!("export const {decl}; export default async s => devices;"),
            "devices.ts",
        )
        .unwrap();
        assert_eq!(script.devices, ["a", "b"]);
        assert!(!script.js.contains("export const"));
    }
}

#[test]
fn devices_rejected() {
    for decl in [
        "export let devices=[]",
        "export const devices=get()",
        "export const devices=[...xs]",
        "export const devices=[1]",
        "export const devices=[`a${x}`]",
        "export const devices=[], x=1",
        "const devices=[]; export { devices }",
        "export const devices=[]; export const other=1",
    ] {
        let err = compile(
            &format!("\n{decl}; export default async s => {{}}"),
            "bad.ts",
        )
        .unwrap_err();
        assert!(
            err.diagnostics
                .iter()
                .any(|d| d.line == 2 && d.column > 0 && d.message.contains("export const devices")),
            "{decl}: {err}"
        );
    }
}
