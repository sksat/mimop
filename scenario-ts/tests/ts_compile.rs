use mimop_scenario_ts::ts::compile;

#[test]
fn strips_types_and_keeps_default_entry() {
    let source = r#"import type { Scenario } from 'mimop-scenario';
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
        "export * from './other'; export default async s => {};",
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
    let js=compile("import { Scenario } from 'mimop-scenario'; export default async (s: Scenario<'pico'>) => { return 1; };", "arrow.ts").unwrap().js;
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
fn components_literals() {
    for decl in [
        "components: ComponentSpec[] = ['a', `b`]",
        "components = ['a','b'] as const",
        "components = ['a','b'] satisfies ComponentSpec[]",
    ] {
        let script = compile(
            &format!("export const {decl}; export default async s => components;"),
            "components.ts",
        )
        .unwrap();
        assert_eq!(script.components, ["a", "b"]);
        assert!(!script.js.contains("export const"));
    }
}

#[test]
fn components_rejected() {
    for decl in [
        "export let components=[]",
        "export const components=get()",
        "export const components=[...xs]",
        "export const components=[1]",
        "export const components=[`a${x}`]",
        "export const components=[], x=1",
        "const components=[]; export { components }",
        "export { components } from './other'",
        "export const components=[]; export const other=1",
    ] {
        let err = compile(
            &format!("\n{decl}; export default async s => {{}}"),
            "bad.ts",
        )
        .unwrap_err();
        assert!(
            err.diagnostics.iter().any(|d| d.line == 2
                && d.column > 0
                && d.message.contains("export const components")),
            "{decl}: {err}"
        );
    }
}
