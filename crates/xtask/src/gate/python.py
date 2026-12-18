"""Use the Python parser for first-party source checks selected by xtask."""
import ast
from pathlib import Path
import sys

PROCESSES = {"subprocess." + name for name in ("run", "Popen", "call", "check_call", "check_output")}


def violations(source: str, filename: str) -> list[str]:
    tree = ast.parse(source, filename, feature_version=(3, 11))
    errors = []
    imports = {}
    paths = set()

    def qualified(expr: ast.expr) -> str:
        name, dot, attr = ast.unparse(expr).partition(".")
        return imports.get(name, name) + dot + attr

    def path_expr(expr: ast.expr) -> bool:
        if isinstance(expr, ast.Call):
            return qualified(expr.func) == "pathlib.Path"
        if isinstance(expr, ast.BinOp):
            return isinstance(expr.op, ast.Div)
        return isinstance(expr, ast.Name) and expr.id in paths

    for node in ast.walk(tree):
        if isinstance(node, ast.ImportFrom) and node.level:
            errors.append(f"{node.lineno}: use an absolute import")
        elif isinstance(node, (ast.Import, ast.ImportFrom)):
            prefix = f"{node.module}." if isinstance(node, ast.ImportFrom) else ""
            for item in node.names:
                imports[item.asname or item.name] = prefix + item.name
        elif isinstance(node, ast.arg) and node.annotation and qualified(node.annotation) == "pathlib.Path":
            paths.add(node.arg)
        elif isinstance(node, ast.Assign) and path_expr(node.value):
            paths.update(target.id for target in node.targets if isinstance(target, ast.Name))

    if not Path(filename).name.startswith("test_"):
        bodies = [tree.body] + [node.body for node in tree.body if isinstance(node, ast.ClassDef)]
        for body in bodies:
            for node in body:
                if not isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)) or node.name.startswith("_"):
                    continue
                args = node.args
                params = [*args.posonlyargs, *args.args, *args.kwonlyargs, args.vararg, args.kwarg]
                missing = [p.arg for p in params if p and p.arg not in ("self", "cls") and not p.annotation]
                if not node.returns:
                    missing.append("return")
                if missing:
                    errors.append(f"{node.lineno}: annotate {node.name} ({', '.join(missing)})")

    for call in (node for node in ast.walk(tree) if isinstance(node, ast.Call)):
        kwargs = {kw.arg: kw.value for kw in call.keywords}
        shell = kwargs.get("shell")
        if isinstance(shell, ast.Constant) and shell.value is True and qualified(call.func) in PROCESSES:
            errors.append(f"{call.lineno}: pass subprocess arguments without shell=True")
        method = call.func
        if not isinstance(method, ast.Attribute) or method.attr not in ("read_text", "write_text"):
            continue
        if path_expr(method.value) and None not in kwargs:
            index = 0 if method.attr == "read_text" else 1
            encoding = call.args[index] if len(call.args) > index else kwargs.get("encoding")
            if encoding is None or (isinstance(encoding, ast.Constant) and encoding.value is None):
                errors.append(f"{call.lineno}: specify the Path.{method.attr} encoding")
    return errors


def main(files: list[str]) -> int:
    failed = False
    for name in files:
        try:
            findings = violations(Path(name).read_text(encoding="utf-8"), name)
        except SyntaxError as error:
            findings = [f"{error.lineno}: {error.msg}"]
        for finding in findings:
            print(f"{name}:{finding}", file=sys.stderr)
            failed = True
    return int(failed)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
