#!/usr/bin/env python3
"""Generate crates/slicer/data/options.json from the Bambu Studio C++ sources.

Parses libslic3r/PrintConfig.cpp (PrintConfigDef::init_common_params and
init_fff_params, including the helper loops), the enum key maps, PrintConfig.hpp
(enum declarations and the PrintObjectConfig / PrintRegionConfig members) and
libslic3r/Preset.cpp (the preset key lists), by interpreting the small C++ subset
used by the option definitions (see cpp_mini.py).

Usage:
  python3 -I crates/slicer/tools/gen_options.py --src reference/BambuStudio \
      [--cli-defaults /tmp/bambu-optgen/defaults.json] --out crates/slicer/data/options.json

--cli-defaults takes the output of
  BambuStudio --export-settings defaults.json
(the full default FullPrintConfig serialized by the app itself). When given,
every parsed default is compared against it, mismatches are reported on stderr,
and the CLI value wins in the output.
"""

import argparse
import copy
import json
import math
import os
import re
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import cpp_mini  # noqa: E402
from cpp_mini import Node, Parser, ParseError, preprocess, tokenize, find_function_body  # noqa: E402

SOURCE_VERSION = '02.09.02.62'

CO_TYPES = {
    'coBool': 'bool', 'coInt': 'int', 'coFloat': 'float', 'coPercent': 'percent',
    'coFloatOrPercent': 'float_or_percent', 'coString': 'string', 'coEnum': 'enum',
    'coPoint': 'point', 'coPoint3': 'point3', 'coBools': 'bools', 'coInts': 'ints',
    'coFloats': 'floats', 'coPercents': 'percents', 'coFloatsOrPercents': 'floats_or_percents',
    'coStrings': 'strings', 'coEnums': 'enums', 'coPoints': 'points',
    'coPointsGroups': 'points_groups', 'coIntsGroups': 'ints_groups',
}
MODES = {'comSimple': 'simple', 'comAdvanced': 'advanced', 'comDevelop': 'develop'}
TRANSLATE_FUNCS = {'L', '_L', '_u8L', '_', 'L_CONTEXT', '_CTX'}

# Explanations for parsed-vs-CLI default differences that are expected.
KNOWN_CLI_DIFFERENCES = {
    'inherits_group': 'ConfigDef default is [] but --export-settings writes the value synthesized by '
                      'PresetBundle::full_config() (one entry per selected print/filament/printer preset); CLI value used',
    'different_settings_to_system': 'ConfigDef default is [] but --export-settings writes the value synthesized by '
                                    'PresetBundle::full_config() (one entry per selected preset); CLI value used',
}

# Preprocessor symbols considered defined when compiling the release app.
PP_DEFINED = {'SLIC3R_GUI': 1}


class Nil:
    def __repr__(self):
        return 'NIL'


NIL = Nil()


class Sym:
    """Unresolved identifier (enum constant etc.)."""

    def __init__(self, name):
        self.name = name

    def __repr__(self):
        return 'Sym(%s)' % self.name


class EnumMap:
    def __init__(self, name):
        self.name = name


class BoostFormat:
    def __init__(self, fmt, args=()):
        self.fmt = fmt
        self.args = list(args)

    def text(self):
        s = self.fmt
        for i, a in enumerate(self.args):
            s = s.replace('%%%d%%' % (i + 1), str(a))
        return s


class DefaultValue:
    def __init__(self, cls, targ, args, brace):
        self.cls = cls      # e.g. ConfigOptionFloatsNullable
        self.targ = targ    # template arg for ConfigOptionEnum<T>
        self.args = args
        self.brace = brace

    @property
    def base(self):
        return self.cls.replace('Nullable', '')

    def is_vector(self):
        b = self.base
        return b in ('ConfigOptionFloats', 'ConfigOptionInts', 'ConfigOptionPercents', 'ConfigOptionBools',
                     'ConfigOptionStrings', 'ConfigOptionPoints', 'ConfigOptionFloatsOrPercents',
                     'ConfigOptionEnumsGeneric', 'ConfigOptionPointsGroups', 'ConfigOptionIntsGroups')

    @property
    def values(self):
        """Vector elements."""
        a = self.args
        if not a:
            return []
        if self.brace:
            if len(a) == 1 and isinstance(a[0], list) and self.base not in ('ConfigOptionPointsGroups', 'ConfigOptionIntsGroups'):
                # T{ {..} } : a single nested list is the element list for vector<double> etc. only when
                # elements themselves aren't lists; {0.0} inside braces is one element
                inner = a[0]
                if len(inner) == 1 and not isinstance(inner[0], list):
                    return [inner[0]]
                return list(inner)
            return list(a)
        # paren construction
        if len(a) == 1 and isinstance(a[0], list):
            return list(a[0])
        if len(a) == 2 and isinstance(a[0], int) and not isinstance(a[0], bool):
            return [a[1]] * a[0]
        if len(a) == 1:
            return [a[0]]
        raise ValueError('cannot interpret vector constructor args %r' % (a,))


class Iter:
    def __init__(self, target):
        self.target = target


class Bound:
    def __init__(self, obj, name):
        self.obj = obj
        self.name = name


class Self:
    pass


SELF = Self()


class OptDef:
    FIELDS = ('label', 'full_label', 'category', 'tooltip', 'sidetext', 'min', 'max', 'max_literal',
              'mode', 'enum_values', 'enum_labels', 'enum_keys_map', 'nullable', 'readonly', 'multiline',
              'full_width', 'is_code', 'height', 'width', 'gui_type', 'gui_flags', 'ratio_over', 'cli',
              'aliases', 'shortcut', 'default_value', 'cli_params', 'printer_technology')

    def __init__(self, key, type_):
        self.__dict__['key'] = key
        self.__dict__['type'] = type_
        self.__dict__['attrs'] = {'enum_values': [], 'enum_labels': [], 'aliases': [], 'shortcut': []}
        self.__dict__['order'] = []  # function + statement order of add() calls

    def get(self, name):
        if name == 'type':
            return self.type
        if name == 'opt_key':
            return self.key
        return self.attrs.get(name)

    def set(self, name, value):
        if name == 'type':
            self.__dict__['type'] = value
        else:
            self.attrs[name] = value


class InterpError(Exception):
    pass


class Interp:
    def __init__(self, enums, keymaps, globals_, notes):
        self.defs = {}
        self.add_order = []
        self.enums = enums          # enum type -> {member: int}
        self.keymaps = keymaps      # enum type -> [(key, int)]
        self.globals = globals_
        self.notes = notes
        self.structs = {}
        self.current_fn = None

    # ---- statements ----
    def run_block(self, stmts, env):
        i = 0
        while i < len(stmts):
            st = stmts[i]
            try:
                r = self.exec_stmt(st, env)
            except (InterpError, ValueError, KeyError, TypeError, AttributeError, IndexError) as e:
                self.notes.append('%s line %d: could not evaluate statement (%s): %s' % (
                    self.current_fn, st.line, e.__class__.__name__, getattr(st, 'text', st.kind)[:200]))
                r = None
            if r in ('break', 'continue', 'return'):
                return r
            i += 1
        return None

    def exec_stmt(self, st, env):
        k = st.kind
        if k == 'empty' or k == 'case':
            return None
        if k == 'block':
            return self.run_block(st.body, dict(env))
        if k == 'expr':
            self.eval(st.expr, env)
            return None
        if k == 'decl':
            val = None
            if st.init is not None:
                val = self.eval(st.init, env)
                m = re.match(r'(?:std::)?vector<(\w+)>', st.type)
                if m and m.group(1) in self.structs and isinstance(val, list):
                    fields = self.structs[m.group(1)]
                    val = [dict(zip(fields, item)) for item in val]
                if isinstance(val, list):
                    val = copy.deepcopy(val)
            env[st.name] = val
            return None
        if k == 'struct':
            self.structs[st.name] = st.fields
            return None
        if k == 'if':
            c = self.eval(st.cond, env)
            if isinstance(c, (Sym, NodeValue)):
                raise InterpError('cannot evaluate condition %s' % st.cond_text)
            if c:
                return self.exec_stmt(st.then, env)
            elif st.other is not None:
                return self.exec_stmt(st.other, env)
            return None
        if k == 'rangefor':
            rng = self.eval(st.rng, env)
            if not isinstance(rng, list):
                raise InterpError('range-for over non-list')
            for item in rng:
                e2 = dict(env)
                e2[st.var] = item
                r = self.exec_stmt(st.body, e2)
                if r == 'break':
                    break
                if r == 'return':
                    return r
            return None
        if k == 'switch':
            v = self.eval(st.expr, env)
            # find the matching case label
            start = None
            for idx, s in enumerate(st.body):
                if s.kind == 'case' and s.expr is not None and self.eval(s.expr, env) == v:
                    start = idx
                    break
            if start is None:
                for idx, s in enumerate(st.body):
                    if s.kind == 'case' and s.expr is None:
                        start = idx
                        break
            if start is None:
                return None
            for s in st.body[start + 1:]:
                if s.kind == 'case':
                    continue
                if s.kind == 'expr' and s.expr.kind == 'call' and s.expr.fn.kind == 'name' and s.expr.fn.name == 'assert':
                    continue
                r = self.exec_stmt(s, env)
                if r == 'break':
                    break
                if r == 'return':
                    return r
            return None
        if k in ('break', 'continue', 'return'):
            return k
        if k == 'unsupported':
            raise InterpError('unsupported construct ' + st.what)
        raise InterpError('unknown statement ' + k)

    # ---- expressions ----
    def lookup_name(self, name, env):
        if name in env:
            return env[name]
        if name in self.globals:
            return self.globals[name]
        if name == 'this':
            return SELF
        if name in CO_TYPES:
            return name
        if name in MODES:
            return name
        if name == 'options':
            return self.defs
        return Sym(name)

    def eval(self, n, env):
        k = n.kind
        if k == 'lit':
            return n.v
        if k == 'name':
            return self.lookup_name(n.name, env)
        if k == 'list':
            return [self.eval(x, env) for x in n.items]
        if k == 'cast':
            v = self.eval(n.a, env)
            if n.type == 'int' and isinstance(v, Sym):
                return v
            if n.type == 'int' and isinstance(v, (float, bool)):
                return int(v)
            return v
        if k == 'un':
            v = self.eval(n.a, env)
            if n.op == '-':
                return -v
            if n.op == '+':
                return v
            if n.op == '!':
                return not v
            if n.op == '&':
                return v
            if n.op == '*':
                return v
            raise InterpError('unary ' + n.op)
        if k == 'bin':
            a = self.eval(n.a, env)
            if n.op == '&&':
                return a and self.eval(n.b, env)
            if n.op == '||':
                return a or self.eval(n.b, env)
            b = self.eval(n.b, env)
            if n.op == '%' and isinstance(a, BoostFormat):
                return BoostFormat(a.fmt, a.args + [b])
            if isinstance(a, Sym) or isinstance(b, Sym):
                if n.op in ('==', '!='):
                    eq = isinstance(a, Sym) and isinstance(b, Sym) and a.name == b.name
                    return eq if n.op == '==' else not eq
                raise InterpError('binary op on unresolved symbol %r %s %r' % (a, n.op, b))
            if n.op == '+':
                return a + b
            if n.op == '-':
                return a - b
            if n.op == '*':
                return a * b
            if n.op == '/':
                return a / b if isinstance(a, float) or isinstance(b, float) else int(a / b)
            if n.op == '==':
                if isinstance(a, Iter) and isinstance(b, Iter):
                    return a.target is b.target
                return a == b
            if n.op == '!=':
                if isinstance(a, Iter) and isinstance(b, Iter):
                    return a.target is not b.target
                return a != b
            if n.op == '<':
                return a < b
            if n.op == '>':
                return a > b
            if n.op == '<=':
                return a <= b
            if n.op == '>=':
                return a >= b
            if n.op == '|':
                return a | b
            raise InterpError('binary ' + n.op)
        if k == 'cond':
            return self.eval(n.a, env) if self.eval(n.c, env) else self.eval(n.b, env)
        if k == 'assign':
            v = self.eval(n.value, env)
            if isinstance(v, list):
                v = copy.deepcopy(v)
            self.assign(n.target, v, env, n.op)
            return v
        if k == 'member':
            obj = self.eval(n.obj, env)
            return self.member(obj, n.name)
        if k == 'index':
            obj = self.eval(n.obj, env)
            return obj[self.eval(n.idx, env)]
        if k == 'ctor':
            return self.construct(n.type, [self.eval(a, env) for a in n.args], n.brace)
        if k == 'call':
            return self.call(n, env)
        raise InterpError('expr kind ' + k)

    def member(self, obj, name):
        if isinstance(obj, OptDef):
            if name in ('set_default_value',):
                return Bound(obj, name)
            return obj.get(name)
        if isinstance(obj, Iter):
            if name == 'second':
                return obj.target
            if name == 'first':
                return obj.target.key
        if isinstance(obj, dict):
            if name in obj:
                return obj[name]
            return Bound(obj, name)
        if isinstance(obj, DefaultValue):
            if name == 'values':
                return obj.values
            if name == 'value':
                return obj.args[0] if obj.args else None
            return Bound(obj, name)
        if isinstance(obj, (str, list, BoostFormat, Self)):
            return Bound(obj, name)
        raise InterpError('member %s of %r' % (name, obj))

    def assign(self, target, v, env, op='='):
        if op != '=':
            cur = self.eval(target, env)
            v = {'+=': lambda a, b: a + b, '-=': lambda a, b: a - b}[op](cur, v)
        if target.kind == 'name':
            env[target.name] = v
            return
        if target.kind == 'member':
            obj = self.eval(target.obj, env)
            if isinstance(obj, OptDef):
                if isinstance(v, BoostFormat):
                    v = v.text()
                obj.set(target.name, v)
                return
            if isinstance(obj, dict):
                obj[target.name] = v
                return
        raise InterpError('cannot assign to %r' % target)

    def construct(self, ty, args, brace):
        base = ty.split('::')[-1] if '<' not in ty else ty
        if ty.startswith('ConfigOption'):
            m = re.match(r'(ConfigOption\w*?)(?:<(.*)>)?$', ty)
            if m:
                return DefaultValue(m.group(1), m.group(2), args, brace)
        if base in ('Vec2d', 'Vec2f', 'Vec2i', 'Point', 'Vec2crd'):
            return ('pt', args[0], args[1])
        if base in ('Vec3d', 'Vec3f'):
            return ('pt3', args[0], args[1], args[2])
        if base == 'FloatOrPercent':
            return ('fop', args[0], bool(args[1]))
        if re.match(r'(std::)?(vector|initializer_list)<', ty):
            if brace:
                return list(args)
            if len(args) == 1 and isinstance(args[0], list):
                return list(args[0])
            if len(args) == 2:
                return [args[1]] * args[0]
            return []
        if ty in ('std::string', 'string'):
            return args[0] if args else ''
        raise InterpError('unknown constructor ' + ty)

    def call(self, n, env):
        fn = n.fn
        if fn.kind == 'name':
            name = fn.name
            if name in TRANSLATE_FUNCS:
                v = self.eval(n.args[0], env)
                return v
            if name in ('assert', 'static_assert', 'UNUSED'):
                return None
            if name == 'append':
                dst = self.eval(n.args[0], env)
                src = self.eval(n.args[1], env)
                dst.extend(copy.deepcopy(src))
                return None
            if name in ('int', 'size_t', 'unsigned'):
                v = self.eval(n.args[0], env)
                return v if isinstance(v, Sym) else int(v)
            if name in ('double', 'float'):
                return float(self.eval(n.args[0], env))
            if name in ('std::string', 'string'):
                return self.eval(n.args[0], env) if n.args else ''
            if name == 'boost::format':
                return BoostFormat(self.eval(n.args[0], env))
            if re.match(r'(boost::)?to_upper_copy', name):
                return self.eval(n.args[0], env).upper()
            if re.match(r'(boost::)?to_lower_copy', name):
                return self.eval(n.args[0], env).lower()
            if name.endswith('::nil_value'):
                return NIL
            m = re.match(r'ConfigOptionEnum<(\w+)>::get_enum_values$', name)
            if m:
                return EnumMap(m.group(1))
            if name.startswith('ConfigOption') or name.split('::')[-1] in ('Vec2d', 'Vec3d', 'FloatOrPercent'):
                return self.construct(name, [self.eval(a, env) for a in n.args], False)
            raise InterpError('unknown function ' + name)
        callee = self.eval(fn, env) if fn.kind != 'member' else None
        if fn.kind == 'member':
            obj = self.eval(fn.obj, env)
            mname = fn.name
            args = [self.eval(a, env) for a in n.args]
            return self.method(obj, mname, args)
        raise InterpError('cannot call %r' % callee)

    def method(self, obj, name, args):
        if obj is SELF:
            if name in ('add', 'add_nullable'):
                key, co = args
                if isinstance(key, BoostFormat):
                    key = key.text()
                if co not in CO_TYPES:
                    raise InterpError('unknown option type %r' % (co,))
                d = self.defs.get(key)
                if d is None:
                    d = OptDef(key, co)
                    self.defs[key] = d
                    self.add_order.append(key)
                else:
                    d.set('type', co)
                    self.notes.append('%s: option "%s" is added more than once; later properties override '
                                      'earlier ones (ConfigDef::add reuses the existing definition)' % (self.current_fn, key))
                if name == 'add_nullable':
                    d.set('nullable', True)
                return d
            raise InterpError('this->' + name)
        if isinstance(obj, OptDef) and name == 'set_default_value':
            obj.set('default_value', args[0])
            return None
        if isinstance(obj, dict) and name == 'find':
            return Iter(obj.get(args[0]))
        if isinstance(obj, dict) and name == 'end':
            return Iter(None)
        if isinstance(obj, list):
            if name in ('push_back', 'emplace_back'):
                obj.append(args[0])
                return None
            if name in ('size',):
                return len(obj)
            if name == 'clear':
                del obj[:]
                return None
        if isinstance(obj, str):
            if name == 'substr':
                pos = args[0]
                return obj[pos:pos + args[1]] if len(args) > 1 else obj[pos:]
            if name == 'find':
                return obj.find(args[0])
            if name in ('length', 'size'):
                return len(obj)
            if name in ('c_str', 'str'):
                return obj
        if isinstance(obj, BoostFormat) and name == 'str':
            return obj.text()
        if isinstance(obj, DefaultValue) and name == 'get':
            return obj
        raise InterpError('unknown method %s on %r' % (name, type(obj).__name__))


class NodeValue:
    pass


# ----------------------------------------------------------------------------
# Enum handling
# ----------------------------------------------------------------------------

def parse_enums(hpp_text):
    """enum [class] Name [: type] { A, B = 3, ... }  ->  {Name: {member: int}}"""
    enums = {}
    for m in re.finditer(r'\benum\s+(class\s+|struct\s+)?(\w+)\s*(?::\s*[\w\s]+)?\{([^}]*)\}', hpp_text):
        name, body = m.group(2), m.group(3)
        members = {}
        val = -1
        for part in body.split(','):
            part = part.strip()
            if not part:
                continue
            mm = re.match(r'(\w+)\s*(?:=\s*(.+))?$', part, re.S)
            if not mm:
                continue
            if mm.group(2) is not None:
                expr = mm.group(2).strip()
                try:
                    val = int(expr, 0)
                except ValueError:
                    val = members.get(expr, val + 1)
            else:
                val += 1
            members[mm.group(1)] = val
        enums[name] = members
    return enums


def parse_keymaps(cpp_text, enums):
    """static [const] t_config_enum_values s_keys_map_X [=] { {"key", value}, ... };"""
    keymaps = {}
    for m in re.finditer(r't_config_enum_values\s+s_keys_map_(\w+)\s*=?\s*\{(.*?)\};', cpp_text, re.S):
        name, body = m.group(1), m.group(2)
        entries = []
        for em in re.finditer(r'\{\s*"((?:[^"\\]|\\.)*)"\s*,\s*([^}]*?)\s*\}', body):
            key = cpp_mini.unescape_c(em.group(1))
            try:
                v = resolve_enum_value(em.group(2), name, enums)
            except ValueError:
                continue
            entries.append((key, v))
        keymaps[name] = entries
    return keymaps


def resolve_enum_value(expr, enum_type, enums):
    if isinstance(expr, Sym):
        expr = expr.name
    if isinstance(expr, bool):
        return int(expr)
    if isinstance(expr, int):
        return expr
    e = expr.strip()
    e = re.sub(r'^\(\s*int\s*\)\s*', '', e)
    mm = re.match(r'^int\s*\((.*)\)$', e)
    if mm:
        e = mm.group(1).strip()
    try:
        return int(e, 0)
    except ValueError:
        pass
    if '::' in e:
        t, mem = e.rsplit('::', 1)
        t = t.split('::')[-1]
        if t in enums and mem in enums[t]:
            return enums[t][mem]
    else:
        if enum_type in enums and e in enums[enum_type]:
            return enums[enum_type][e]
        for t, mem in enums.items():
            if e in mem:
                return mem[e]
    raise ValueError('cannot resolve enum constant %r (%s)' % (expr, enum_type))


# ----------------------------------------------------------------------------
# Serialization (mirrors Slic3r ConfigOption*::serialize/vserialize)
# ----------------------------------------------------------------------------

def fmt_double(v):
    """std::ostream << double with default flags (precision 6, %g)."""
    if v is NIL or (isinstance(v, float) and math.isnan(v)):
        return 'nil'
    v = float(v)
    s = '%g' % v
    if s == '-0':
        s = '-0'
    return s


def fmt_int(v):
    if v is NIL:
        return 'nil'
    return str(int(v))


def fmt_bool(v):
    if v is NIL:
        return 'nil'
    return '1' if v else '0'


def enum_key_for(enum_type, value, keymaps, enums, generic):
    if enum_type not in keymaps:
        raise ValueError('no key map for enum %s' % enum_type)
    iv = resolve_enum_value(value, enum_type, enums)
    pairs = sorted(keymaps[enum_type])  # std::map is ordered by key
    hits = [k for k, v in pairs if v == iv]
    if not hits:
        raise ValueError('value %r not in key map %s' % (value, enum_type))
    # ConfigOptionEnum<T> uses names[] built by overwriting (last wins);
    # ConfigOptionEnumGeneric/EnumsGeneric search the map (first wins).
    return hits[0] if generic else hits[-1]


def serialize_default(d, dv, keymaps, enums):
    if dv is None:
        return None
    base = dv.base
    t = d.type
    enum_type = d.get('enum_keys_map').name if isinstance(d.get('enum_keys_map'), EnumMap) else None
    if base == 'ConfigOptionBool':
        return fmt_bool(dv.args[0] if dv.args else False)
    if base == 'ConfigOptionInt':
        v = dv.args[0] if dv.args else 0
        return fmt_int(resolve_enum_value(v, enum_type, enums) if isinstance(v, Sym) else v)
    if base == 'ConfigOptionFloat':
        return fmt_double(dv.args[0] if dv.args else 0.0)
    if base == 'ConfigOptionPercent':
        return fmt_double(dv.args[0] if dv.args else 0.0) + '%'
    if base == 'ConfigOptionFloatOrPercent':
        if not dv.args:
            return '0'
        v = dv.args[0]
        pct = bool(dv.args[1]) if len(dv.args) > 1 else False
        return fmt_double(v) + ('%' if pct else '')
    if base == 'ConfigOptionString':
        return dv.args[0] if dv.args else ''
    if base == 'ConfigOptionPoint':
        p = dv.args[0] if dv.args else ('pt', 0, 0)
        return '%s,%s' % (fmt_double(p[1]), fmt_double(p[2]))
    if base == 'ConfigOptionPoint3':
        p = dv.args[0] if dv.args else ('pt3', 0, 0, 0)
        return '%s,%s,%s' % (fmt_double(p[1]), fmt_double(p[2]), fmt_double(p[3]))
    if base == 'ConfigOptionEnum':
        return enum_key_for(dv.targ, dv.args[0], keymaps, enums, generic=False)
    if base == 'ConfigOptionEnumGeneric':
        return enum_key_for(enum_type, dv.args[0], keymaps, enums, generic=True)
    vals = dv.values
    if base == 'ConfigOptionFloats':
        return [fmt_double(v) for v in vals]
    if base == 'ConfigOptionInts':
        return [fmt_int(resolve_enum_value(v, enum_type, enums) if isinstance(v, Sym) else v) for v in vals]
    if base == 'ConfigOptionPercents':
        return [fmt_double(v) + ('%' if v is not NIL else '') for v in vals]
    if base == 'ConfigOptionBools':
        return [fmt_bool(v) for v in vals]
    if base == 'ConfigOptionStrings':
        return [v for v in vals]
    if base == 'ConfigOptionPoints':
        return ['%sx%s' % (fmt_double(p[1]), fmt_double(p[2])) for p in vals]
    if base == 'ConfigOptionFloatsOrPercents':
        out = []
        for v in vals:
            if v is NIL:
                out.append('nil')
            else:
                out.append(fmt_double(v[1]) + ('%' if v[2] else ''))
        return out
    if base == 'ConfigOptionEnumsGeneric':
        return [enum_key_for(enum_type, v, keymaps, enums, generic=True) for v in vals]
    if base in ('ConfigOptionPointsGroups', 'ConfigOptionIntsGroups'):
        if not vals:
            return []
        raise ValueError('non-empty %s default not supported' % base)
    raise ValueError('unknown default class %s for %s' % (dv.cls, t))


# ----------------------------------------------------------------------------
# Other sources
# ----------------------------------------------------------------------------

def parse_string_list(text):
    return [t.val for t in tokenize(text) if t.kind == 'str']


def parse_preset_lists(preset_cpp):
    lists = {}
    for m in re.finditer(r'std::vector<std::string>\s+s_Preset_(\w+?)_options\s*\{(.*?)\};', preset_cpp, re.S):
        lists[m.group(1)] = parse_string_list(m.group(2))
    return lists


def parse_member_list(cpp, func, member):
    toks = tokenize(cpp)
    rng = find_function_body(toks, 'PrintConfigDef::' + func)
    if rng is None:
        return None
    body = toks[rng[0]:rng[1]]
    for i, t in enumerate(body):
        if t.val == member and i + 2 < len(body) and body[i + 1].val == '=' and body[i + 2].val == '{':
            out = []
            j = i + 3
            while body[j].val != '}':
                if body[j].kind == 'str':
                    out.append(body[j].val)
                j += 1
            return out
    return None


def parse_config_class_members(hpp, class_name):
    m = re.search(r'PRINT_CONFIG_CLASS_DEFINE\(\s*' + class_name + r'\s*,(.*?)\n\)', hpp, re.S)
    if not m:
        return None
    return re.findall(r'\(\(\s*[\w:<>, ]+?\s*,\s*(\w+)\s*\)\)', m.group(1))


def parse_global_string_vectors(cpp):
    """Top-level `const std::vector<std::string> NAME = { ... };`"""
    out = {}
    for m in re.finditer(r'^(?:static\s+)?(?:const\s+)?std::vector<std::string>\s+(\w+)\s*=?\s*\{(.*?)\};', cpp, re.S | re.M):
        out[m.group(1)] = parse_string_list(m.group(2))
    return out


# ----------------------------------------------------------------------------
# Main
# ----------------------------------------------------------------------------

def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('--src', required=True, help='BambuStudio source root')
    ap.add_argument('--out', required=True)
    ap.add_argument('--cli-defaults', help='JSON written by `BambuStudio --export-settings`')
    args = ap.parse_args()

    lib = os.path.join(args.src, 'src', 'libslic3r')
    notes = []

    def read(p):
        with open(os.path.join(lib, p), encoding='utf-8') as f:
            return f.read()

    cpp = preprocess(read('PrintConfig.cpp'), dict(PP_DEFINED))
    hpp = preprocess(read('PrintConfig.hpp'), dict(PP_DEFINED))
    preset_cpp = preprocess(read('Preset.cpp'), dict(PP_DEFINED))

    enums = {}
    for extra in ('Config.hpp', 'CommonDefs.hpp'):
        if os.path.exists(os.path.join(lib, extra)):
            enums.update(parse_enums(preprocess(read(extra), dict(PP_DEFINED))))
    enums.update(parse_enums(hpp))
    keymaps = parse_keymaps(cpp, enums)
    globals_ = parse_global_string_vectors(cpp)

    interp = Interp(enums, keymaps, globals_, notes)
    toks = tokenize(cpp)
    for fn in ('init_common_params', 'init_fff_params'):
        rng = find_function_body(toks, 'PrintConfigDef::' + fn)
        if rng is None:
            notes.append('function PrintConfigDef::%s not found' % fn)
            continue
        p = Parser(toks[rng[0]:rng[1]])
        stmts = []
        while p.peek().kind != 'eof':
            start = p.i
            try:
                stmts.append(p.parse_statement())
            except ParseError as e:
                # skip to next ';' and record
                p.i = start
                depth = 0
                while p.peek().kind != 'eof':
                    tk = p.next()
                    if tk.val in ('(', '{', '['):
                        depth += 1
                    elif tk.val in (')', '}', ']'):
                        depth -= 1
                    elif tk.val == ';' and depth <= 0:
                        break
                notes.append('%s: parse error near line %d: %s' % (fn, toks[rng[0] + start].line, e))
        interp.current_fn = fn
        interp.run_block(stmts, {})
    notes.append('PrintConfigDef::init_sla_params (SLA-only options) is intentionally not parsed; '
                 'the CLI-only ConfigDefs (CLIActionsConfigDef, CLITransformConfigDef, CLIMiscConfigDef) are not included either')

    # --- auxiliary lists ---
    preset_lists = parse_preset_lists(preset_cpp)
    extruder_keys = parse_member_list(cpp, 'init_extruder_option_keys', 'm_extruder_option_keys') or []
    filament_keys = parse_member_list(cpp, 'init_filament_option_keys', 'm_filament_option_keys') or []
    object_keys = parse_config_class_members(hpp, 'PrintObjectConfig') or []
    region_keys = parse_config_class_members(hpp, 'PrintRegionConfig') or []
    per_object = set(object_keys) | set(region_keys)

    def dedupe(seq):
        seen, out = set(), []
        for x in seq:
            if x not in seen:
                seen.add(x)
                out.append(x)
        return out

    printer_raw = preset_lists.get('printer', []) + preset_lists.get('machine_limits', []) + extruder_keys
    printer_list = dedupe(printer_raw)
    if len(printer_list) != len(printer_raw):
        dups = sorted({k for k in printer_raw if printer_raw.count(k) > 1})
        notes.append('preset_keys.printer: Preset::printer_options() = printer + machine_limits + extruder_option_keys '
                     'contains duplicates %s; kept first occurrence only' % dups)
    preset_keys = {
        'print': dedupe(preset_lists.get('print', [])),
        'filament': dedupe(preset_lists.get('filament', [])),
        'printer': printer_list,
    }
    membership = {}
    for pt in ('print', 'filament', 'printer'):
        for k in preset_keys[pt]:
            membership.setdefault(k, []).append(pt)

    # --- build output ---
    options = {}
    default_errors = []
    for key in interp.add_order:
        d = interp.defs[key]
        a = d.attrs
        try:
            default = serialize_default(d, a.get('default_value'), keymaps, enums)
        except (ValueError, KeyError, TypeError, IndexError) as e:
            default = None
            default_errors.append(key)
            notes.append('default of "%s" could not be serialized: %s' % (key, e))

        def s(name):
            v = a.get(name)
            if isinstance(v, BoostFormat):
                v = v.text()
            if v is None:
                return None
            if not isinstance(v, str):
                raise ValueError('%s.%s is not a string: %r' % (key, name, v))
            # The app treats an empty label/tooltip/... exactly like an unset one.
            return v if v != '' else None

        def num(name):
            v = a.get(name)
            if v is None:
                return None
            if isinstance(v, Sym):
                notes.append('%s.%s: unresolved %s' % (key, name, v.name))
                return None
            if isinstance(v, float) and v.is_integer():
                return int(v)
            return v

        mode = a.get('mode')
        gui_type = a.get('gui_type')
        if isinstance(gui_type, Sym):
            gui_type = gui_type.name.split('::')[-1]
        if gui_type == 'undefined':
            gui_type = None
        ev = a.get('enum_values') or []
        el = a.get('enum_labels') or []
        pts = membership.get(key, [])
        height = a.get('height')
        o = {
            'key': key,
            'type': CO_TYPES[d.type],
            'label': s('label'),
            'full_label': s('full_label'),
            'category': s('category'),
            'tooltip': s('tooltip'),
            'sidetext': s('sidetext'),
            'min': num('min'),
            'max': num('max'),
            'max_literal': num('max_literal'),
            'mode': MODES[mode if isinstance(mode, str) else 'comSimple'],
            'enum_values': list(ev) if ev else None,
            'enum_labels': list(el) if el else None,
            'default': default,
            'nullable': bool(a.get('nullable')),
            'readonly': bool(a.get('readonly')),
            'multiline': bool(a.get('multiline')),
            'full_width': bool(a.get('full_width')),
            'is_code': bool(a.get('is_code')),
            'height': height if isinstance(height, int) and height >= 0 else None,
            'gui_type': gui_type,
            'gui_flags': s('gui_flags'),
            'preset_type': pts[0] if pts else None,
            'per_object': key in per_object,
        }
        if len(pts) > 1:
            o['preset_types'] = pts
        if isinstance(a.get('enum_keys_map'), EnumMap):
            o['enum_type'] = a['enum_keys_map'].name
        ratio = s('ratio_over')
        if ratio:
            o['ratio_over'] = ratio
        if a.get('aliases'):
            o['aliases'] = list(a['aliases'])
        if (o['type'] in ('enum', 'enums')) and o['enum_values'] is None:
            notes.append('enum option "%s" defines no enum_values' % key)
        options[key] = o

    multi = sorted(k for k, v in membership.items() if len(v) > 1)
    if multi:
        notes.append('keys present in more than one preset list (preset_type = first of print/filament/printer, '
                     'all listed in "preset_types"): %s' % ', '.join(multi))
    for pt, lst in preset_keys.items():
        missing = [k for k in lst if k not in options]
        if missing:
            notes.append('preset_keys.%s references keys with no parsed definition: %s' % (pt, ', '.join(missing)))
    for nm, lst in (('object_config_keys', object_keys), ('region_config_keys', region_keys)):
        missing = [k for k in lst if k not in options]
        if missing:
            notes.append('%s references keys with no parsed definition: %s' % (nm, ', '.join(missing)))

    # --- CLI defaults cross-check ---
    if args.cli_defaults:
        with open(args.cli_defaults, encoding='utf-8') as f:
            cli = json.load(f)
        mism = []
        for k in sorted(cli):
            if k not in options:
                continue
            if options[k]['default'] != cli[k]:
                mism.append(k)
                print('default mismatch %-45s parsed=%s cli=%s' % (
                    k, json.dumps(options[k]['default'], ensure_ascii=False)[:80],
                    json.dumps(cli[k], ensure_ascii=False)[:80]), file=sys.stderr)
                options[k]['default'] = cli[k]
        extra = sorted(k for k in cli if k not in options)
        absent = sorted(k for k in options if k not in cli)
        print('CLI defaults: %d keys, %d mismatches, %d CLI keys without option def, %d options absent from CLI' % (
            len(cli), len(mism), len(extra), len(absent)), file=sys.stderr)
        for k in mism:
            if k in KNOWN_CLI_DIFFERENCES:
                notes.append('default of "%s": %s' % (k, KNOWN_CLI_DIFFERENCES[k]))
        if mism:
            notes.append('defaults replaced by the app\'s --export-settings value (parsed value differed): %s'
                         % ', '.join(mism))
        if extra:
            notes.append('--export-settings keys that are not option definitions (ignored): %s' % ', '.join(extra))
        if absent:
            notes.append('options absent from --export-settings (parsed default kept): %s' % ', '.join(absent))

    # stable ordering of notes
    seen = set()
    unparsed = []
    for n in notes:
        if n not in seen:
            seen.add(n)
            unparsed.append(n)

    out = {
        'source_version': SOURCE_VERSION,
        'options': {k: options[k] for k in sorted(options)},
        'preset_keys': preset_keys,
        'extruder_option_keys': extruder_keys,
        'filament_option_keys': filament_keys,
        'object_config_keys': object_keys,
        'region_config_keys': region_keys,
        'unparsed': unparsed,
    }
    os.makedirs(os.path.dirname(os.path.abspath(args.out)), exist_ok=True)
    with open(args.out, 'w', encoding='utf-8') as f:
        json.dump(out, f, indent=1, ensure_ascii=False, sort_keys=False)
        f.write('\n')
    print('wrote %s: %d options, %d notes' % (args.out, len(options), len(unparsed)), file=sys.stderr)


if __name__ == '__main__':
    main()
