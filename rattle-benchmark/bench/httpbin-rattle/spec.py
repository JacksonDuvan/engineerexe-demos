"""Writes spec.json: flasgger's Swagger document for httpbin, from the docstrings in core.py.

It parses the source and runs none of it. Usage: spec.py <httpbin folder> <output>
"""

import ast
import inspect
import json
import re
import sys
from pathlib import Path

import yaml

OPTIONAL_FIELDS = ["tags", "consumes", "produces", "schemes", "security", "deprecated", "operationId", "externalDocs"]
HIDDEN_VERBS = {"HEAD", "OPTIONS"}

folder = Path(sys.argv[1])
tree = ast.parse((folder / "core.py").read_text())
version = (folder / "VERSION").read_text().strip()

constants = {"version": version}
template = None
views = []
for node in tree.body:
    if isinstance(node, ast.Assign) and isinstance(node.targets[0], ast.Name):
        name = node.targets[0].id
        if name == "template":
            code = compile(ast.Expression(node.value), "template", "eval")
            template = eval(code, {"__builtins__": {}}, constants)
        elif name.endswith("_METHODS"):
            constants[name] = ast.literal_eval(node.value)
    if not isinstance(node, ast.FunctionDef):
        continue
    for decorator in node.decorator_list:
        if not (isinstance(decorator, ast.Call) and ast.unparse(decorator.func) == "app.route"):
            continue
        methods = ["GET"]
        for keyword in decorator.keywords:
            if keyword.arg == "methods":
                value = keyword.value
                methods = constants[value.id] if isinstance(value, ast.Name) else ast.literal_eval(value)
        views.append((ast.literal_eval(decorator.args[0]), list(methods), ast.get_docstring(node, clean=False)))

paths = {}
for rule, methods, doc in views:
    if not doc or "---" not in doc:
        continue
    text = inspect.cleandoc(doc)
    end = text.index("---")
    summary, _, description = text[:end].partition("\n")
    swag = yaml.safe_load(text[end + 4:])
    if not swag:
        continue
    operations = paths.setdefault(re.sub(r"<(?:[^:<>]+:)?([^<>]+)>", r"{\1}", rule), {})
    for method in methods:
        if method in HIDDEN_VERBS:
            continue
        verb = method.lower()
        own = swag.get(verb, {}) if isinstance(swag.get(verb), dict) else {}
        operation = {"summary": summary, "description": description}
        operation["responses"] = {str(code): value for code, value in swag.get("responses", {}).items()}
        operation["parameters"] = swag.get("parameters", [])
        if not operation["parameters"] and verb in ("get", "post", "put", "delete"):
            operation["parameters"] = own.get("parameters", [])
        operation = {key: value for key, value in operation.items() if value}
        for field in OPTIONAL_FIELDS:
            if field in swag:
                is_list = field not in ("produces", "consumes") or isinstance(swag[field], list)
                operation[field] = swag[field] if is_list else [swag[field]]
        operations[verb] = operation

document = {"definitions": {}, **template, "paths": paths}
Path(sys.argv[2]).write_text(json.dumps(document, indent=1, sort_keys=True) + "\n")
print(len(paths), "paths")
