#!/usr/bin/env python3
"""Generate crates/slicer/data/layout.json from Bambu Studio's GUI sources.

Parses (stdlib only, no compiler needed):
  * src/slic3r/GUI/Tab.cpp            TabPrint::build, TabFilament::build, TabPrinter::build_fff
  * src/slic3r/GUI/GUI_Factories.cpp  object / part "Add settings" categories, frequent bundle,
                                      object-table category settings, category icons
  * src/libslic3r/PrintConfig.cpp     free helpers called while building pages (get_ams_*),
                                      option categories (fallback when options.json is absent)
  * src/libslic3r/PrintConfig.hpp     enums, `inline constexpr const char*` key constants,
                                      PrintObjectConfig / PrintRegionConfig members (fallback)

The tab builders are executed by a small C++-subset interpreter: statements, blocks, if/else,
range-for and C-style for, switch, lambdas, and inlining of the Tab helper functions that build
pages (build_filament_page, add_filament_overrides_page, build_unregular_pages,
build_kinematics_page, append_option_line, build_ams_filament_time_options, create_line_with_widget,
append_multi_nozzle_auto_line, ...). Runtime-dependent `if` conditions are not evaluated: both
branches are executed and the elements they add carry a "condition" string with the residual
C++ condition text.

Usage:
  python3 -I crates/slicer/tools/gen_layout.py --src reference/BambuStudio \
      --options crates/slicer/data/options.json --out crates/slicer/data/layout.json
"""

import argparse
import copy
import json
import os
import re
import sys

SOURCE_VERSION = "02.09.02.62"

# --------------------------------------------------------------------------------------------
# Preprocessing
# --------------------------------------------------------------------------------------------


def strip_comments(src):
    """Remove // and /* */ comments, keeping string/char literals and newlines intact."""
    out = []
    i, n = 0, len(src)
    while i < n:
        c = src[i]
        if c == '/' and i + 1 < n and src[i + 1] == '/':
            j = src.find('\n', i)
            if j < 0:
                break
            i = j
            continue
        if c == '/' and i + 1 < n and src[i + 1] == '*':
            j = src.find('*/', i + 2)
            if j < 0:
                break
            out.append('\n' * src.count('\n', i, j))
            out.append(' ')
            i = j + 2
            continue
        if c == '"' or c == "'":
            j = i + 1
            while j < n and src[j] != c:
                if src[j] == '\\':
                    j += 1
                elif src[j] == '\n':
                    break
                j += 1
            out.append(src[i:j + 1])
            i = j + 1
            continue
        out.append(c)
        i += 1
    return ''.join(out)


DEFINED_MACROS = set()  # nothing relevant is defined (HAS_PRESSURE_EQUALIZER, WIN32, ... are off)


def eval_pp_condition(kind, expr):
    expr = expr.strip()
    if kind == 'ifdef':
        return expr in DEFINED_MACROS
    if kind == 'ifndef':
        return expr not in DEFINED_MACROS
    if re.fullmatch(r'\d+', expr):
        return int(expr) != 0
    m = re.fullmatch(r'!?\s*defined\s*\(?\s*(\w+)\s*\)?', expr)
    if m:
        v = m.group(1) in DEFINED_MACROS
        return (not v) if expr.startswith('!') else v
    # Unknown expressions (platform checks, ...) are treated as false; none of them guard
    # page building code.
    return False


def preprocess(src):
    """Strip comments and evaluate #if/#ifdef/#else/#endif; blank out all directives."""
    src = strip_comments(src)
    lines = src.split('\n')
    out = []
    stack = []  # entries: [parent_active, this_branch_active, any_branch_taken]
    active = True
    cont = False
    for line in lines:
        s = line.strip()
        if cont:
            cont = s.endswith('\\')
            out.append('')
            continue
        if s.startswith('#'):
            d = s[1:].strip()
            m = re.match(r'(ifdef|ifndef|if|elif|else|endif)\b(.*)', d)
            if m:
                kind, rest = m.group(1), m.group(2)
                if kind in ('if', 'ifdef', 'ifndef'):
                    c = eval_pp_condition(kind, rest) if active else False
                    stack.append([active, c, c])
                    active = active and c
                elif kind == 'elif':
                    top = stack[-1]
                    c = (not top[2]) and eval_pp_condition('if', rest)
                    top[1] = c
                    top[2] = top[2] or c
                    active = top[0] and c
                elif kind == 'else':
                    top = stack[-1]
                    c = not top[2]
                    top[1] = c
                    top[2] = True
                    active = top[0] and c
                elif kind == 'endif':
                    top = stack.pop()
                    active = top[0]
            cont = s.endswith('\\')
            out.append('')
            continue
        out.append(line if active else '')
    return '\n'.join(out)


# --------------------------------------------------------------------------------------------
# Tokenizer
# --------------------------------------------------------------------------------------------

TOKEN_RE = re.compile(r'''
    (?P<ws>\s+)
  | (?P<str>(?:u8|u|U|L)?"(?:\\.|[^"\\\n])*")
  | (?P<chr>(?:u8|u|U|L)?'(?:\\.|[^'\\\n])*')
  | (?P<num>(?:0[xX][0-9a-fA-F]+|\d+\.?\d*(?:[eE][-+]?\d+)?|\.\d+(?:[eE][-+]?\d+)?)[uUlLfF]*)
  | (?P<id>[A-Za-z_]\w*)
  | (?P<op>->\*|<<=|>>=|\.\.\.|->|::|\+\+|--|<<|>>|<=|>=|==|!=|&&|\|\||\+=|-=|\*=|/=|%=|&=|\|=|\^=|[-+*/%<>=!&|^~?:;,.()\[\]{}#\\])
''', re.X)


class Tok:
    __slots__ = ('kind', 'val', 'start', 'end')

    def __init__(self, kind, val, start, end):
        self.kind, self.val, self.start, self.end = kind, val, start, end

    def __repr__(self):
        return '%s:%r' % (self.kind, self.val)


def unescape(s):
    out = []
    i = 0
    simple = {'n': '\n', 't': '\t', 'r': '\r', '\\': '\\', '"': '"', "'": "'", '0': '\0', 'a': '\a',
              'b': '\b', 'f': '\f', 'v': '\v', '?': '?'}
    while i < len(s):
        c = s[i]
        if c == '\\' and i + 1 < len(s):
            d = s[i + 1]
            if d == 'x':
                m = re.match(r'[0-9a-fA-F]+', s[i + 2:])
                out.append(chr(int(m.group(0), 16)))
                i += 2 + len(m.group(0))
                continue
            if d in '01234567' and d != '0' or (d == '0' and i + 2 < len(s) and s[i + 2] in '01234567'):
                m = re.match(r'[0-7]{1,3}', s[i + 1:])
                out.append(chr(int(m.group(0), 8)))
                i += 1 + len(m.group(0))
                continue
            out.append(simple.get(d, d))
            i += 2
            continue
        out.append(c)
        i += 1
    return ''.join(out)


def tokenize(src):
    toks = []
    pos, n = 0, len(src)
    while pos < n:
        m = TOKEN_RE.match(src, pos)
        if not m:
            raise SyntaxError('cannot tokenize at %r' % src[pos:pos + 40])
        kind = m.lastgroup
        text = m.group(0)
        if kind != 'ws':
            if kind == 'str':
                body = text[text.index('"') + 1:-1]
                toks.append(Tok('str', unescape(body), m.start(), m.end()))
            elif kind == 'chr':
                body = text[text.index("'") + 1:-1]
                toks.append(Tok('chr', unescape(body), m.start(), m.end()))
            else:
                toks.append(Tok(kind, text, m.start(), m.end()))
        pos = m.end()
    return toks


# --------------------------------------------------------------------------------------------
# AST
# --------------------------------------------------------------------------------------------


class Node:
    def __init__(self, kind, start, end, **kw):
        self.kind = kind
        self.start = start
        self.end = end
        self.__dict__.update(kw)

    def __repr__(self):
        return 'Node(%s)' % self.kind


KEYWORD_STMTS = {'if', 'for', 'while', 'do', 'switch', 'return', 'break', 'continue', 'case', 'default',
                 'else', 'goto', 'try', 'throw', 'delete'}
DECL_PREFIX = {'const', 'static', 'constexpr', 'volatile', 'mutable', 'unsigned', 'signed', 'struct',
               'class', 'typename', 'inline', 'thread_local'}
NOT_TYPES = KEYWORD_STMTS | {'new', 'this', 'true', 'false', 'nullptr', 'sizeof', 'operator', 'using',
                             'namespace', 'template'}


class Parser:
    def __init__(self, toks, src):
        self.t = toks
        self.src = src

    # ---- helpers
    def peek(self, i, k=0):
        j = i + k
        return self.t[j] if j < len(self.t) else None

    def is_op(self, i, v):
        tk = self.peek(i)
        return tk is not None and tk.kind == 'op' and tk.val == v

    def match_close(self, i):
        """i points at ( [ or {; return index of the matching closer."""
        pairs = {'(': ')', '[': ']', '{': '}'}
        opener = self.t[i].val
        closer = pairs[opener]
        depth = 0
        j = i
        while j < len(self.t):
            tk = self.t[j]
            if tk.kind == 'op':
                if tk.val in pairs:
                    depth += 1
                elif tk.val in (')', ']', '}'):
                    depth -= 1
                    if depth == 0:
                        if tk.val != closer:
                            raise SyntaxError('mismatched bracket near %r' % self.text(i, j + 1)[:80])
                        return j
            j += 1
        raise SyntaxError('unbalanced bracket')

    def text(self, i, j):
        if i >= j:
            return ''
        return re.sub(r'\s+', ' ', self.src[self.t[i].start:self.t[j - 1].end]).strip()

    def split_top(self, i, j, sep=','):
        """Split token range [i, j) at top-level separators; returns list of (a, b) ranges."""
        parts = []
        depth = 0
        a = i
        k = i
        while k < j:
            tk = self.t[k]
            if tk.kind == 'op':
                if tk.val in ('(', '[', '{'):
                    depth += 1
                elif tk.val in (')', ']', '}'):
                    depth -= 1
                elif tk.val == sep and depth == 0:
                    parts.append((a, k))
                    a = k + 1
            k += 1
        if a < j or parts:
            parts.append((a, j))
        return [p for p in parts if p[0] < p[1]] if sep == ',' else parts

    def try_template_args(self, i, limit):
        """If t[i] is '<' opening template args, return index after the closing '>'; else None."""
        if not self.is_op(i, '<'):
            return None
        depth = 0
        k = i
        paren = 0
        while k < limit:
            tk = self.t[k]
            if tk.kind == 'op':
                v = tk.val
                if v == '<':
                    depth += 1
                elif v == '>':
                    depth -= 1
                elif v == '>>':
                    depth -= 2
                elif v in ('(', '['):
                    paren += 1
                elif v in (')', ']'):
                    paren -= 1
                    if paren < 0:
                        return None
                elif v in (';', '{', '}', '&&', '||', '==', '!=', '?', '+', '-', '/', '%', '=', '+=', '-=', '<<'):
                    return None
                if depth <= 0:
                    nxt = self.peek(k + 1)
                    if nxt is not None and ((nxt.kind == 'op' and nxt.val in ('(', '{', '::', ')', ',', '>', '&', '*'))
                                            or nxt.kind == 'id'):
                        return k + 1
                    return None
            k += 1
        return None

    # ---- statements
    def parse_block_items(self, i, j):
        stmts = []
        while i < j:
            st, i = self.parse_stmt(i, j)
            if st is not None:
                stmts.append(st)
        return stmts

    def find_semicolon(self, i, j):
        depth = 0
        k = i
        while k < j:
            tk = self.t[k]
            if tk.kind == 'op':
                if tk.val in ('(', '[', '{'):
                    depth += 1
                elif tk.val in (')', ']', '}'):
                    depth -= 1
                elif tk.val == ';' and depth == 0:
                    return k
            k += 1
        return j

    def parse_stmt(self, i, j):
        tk = self.t[i]
        if tk.kind == 'op':
            if tk.val == ';':
                return None, i + 1
            if tk.val == '{':
                e = self.match_close(i)
                return Node('block', i, e + 1, body=self.parse_block_items(i + 1, e)), e + 1
        if tk.kind == 'id':
            v = tk.val
            if v == 'if':
                e = self.match_close(i + 1)
                cond = self.parse_expr(i + 2, e)
                then, k = self.parse_stmt(e + 1, j)
                els = None
                if k < j and self.t[k].kind == 'id' and self.t[k].val == 'else':
                    els, k = self.parse_stmt(k + 1, j)
                return Node('if', i, k, cond=cond, then=then, els=els), k
            if v == 'for':
                e = self.match_close(i + 1)
                body, k = self.parse_stmt(e + 1, j)
                semis = [p for p in self.split_top(i + 2, e, ';')]
                if len(semis) == 1:
                    # range-for: find top-level ':'
                    a, b = i + 2, e
                    c = None
                    depth = 0
                    for q in range(a, b):
                        t2 = self.t[q]
                        if t2.kind == 'op':
                            if t2.val in ('(', '[', '{'):
                                depth += 1
                            elif t2.val in (')', ']', '}'):
                                depth -= 1
                            elif t2.val == ':' and depth == 0:
                                c = q
                                break
                    var = None
                    for q in range(c - 1, a - 1, -1):
                        if self.t[q].kind == 'id':
                            var = self.t[q].val
                            break
                    rng = self.parse_expr(c + 1, b)
                    return Node('rangefor', i, k, var=var, rng=rng, body=body), k
                (a1, b1), (a2, b2), (a3, b3) = semis[0], semis[1], semis[2]
                init = self.parse_simple(a1, b1) if a1 < b1 else None
                cond = self.parse_expr(a2, b2) if a2 < b2 else None
                step = self.parse_expr(a3, b3) if a3 < b3 else None
                return Node('for', i, k, init=init, cond=cond, step=step, body=body), k
            if v == 'while':
                e = self.match_close(i + 1)
                body, k = self.parse_stmt(e + 1, j)
                return Node('unknown', i, k, text=self.text(i, k)), k
            if v == 'do':
                body, k = self.parse_stmt(i + 1, j)
                s = self.find_semicolon(k, j)
                return Node('unknown', i, s + 1, text=self.text(i, s + 1)), s + 1
            if v == 'switch':
                e = self.match_close(i + 1)
                expr = self.parse_expr(i + 2, e)
                body, k = self.parse_stmt(e + 1, j)
                return Node('switch', i, k, expr=expr, body=body), k
            if v == 'case':
                k = i + 1
                while not (self.t[k].kind == 'op' and self.t[k].val == ':'):
                    k += 1
                return Node('case', i, k + 1, expr=self.parse_expr(i + 1, k)), k + 1
            if v == 'default' and self.is_op(i + 1, ':'):
                return Node('default', i, i + 2), i + 2
            if v == 'return':
                s = self.find_semicolon(i, j)
                expr = self.parse_expr(i + 1, s) if i + 1 < s else None
                return Node('return', i, s + 1, expr=expr), s + 1
            if v == 'break':
                return Node('break', i, i + 2), i + 2
            if v == 'continue':
                return Node('continue', i, i + 2), i + 2
            if v in ('try', 'throw', 'goto', 'delete'):
                s = self.find_semicolon(i, j)
                return Node('unknown', i, s + 1, text=self.text(i, s + 1)), s + 1
            if v in ('struct', 'class') and self.peek(i, 2) is not None and self.is_op(i + 2, '{'):
                e = self.match_close(i + 2)
                s = self.find_semicolon(e, j)
                return Node('unknown', i, s + 1, text=self.text(i, s + 1)), s + 1
        s = self.find_semicolon(i, j)
        return self.parse_simple(i, s), s + 1

    def try_decl(self, i, j):
        """Detect a declaration starting at i. Returns (type_text, names_start) or None."""
        k = i
        while k < j and self.t[k].kind == 'id' and self.t[k].val in DECL_PREFIX:
            k += 1
        if k >= j or self.t[k].kind != 'id' or self.t[k].val in NOT_TYPES:
            return None
        tstart = k
        if self.t[k].val == 'auto':
            k += 1
        else:
            # qualified type name
            if self.is_op(k, '::'):
                k += 1
            while True:
                if k >= j or self.t[k].kind != 'id':
                    return None
                k += 1
                ta = self.try_template_args(k, j)
                if ta is not None:
                    k = ta
                if self.is_op(k, '::'):
                    k += 1
                    continue
                break
        while k < j and self.t[k].kind == 'op' and self.t[k].val in ('*', '&', '&&'):
            k += 1
        while k < j and self.t[k].kind == 'id' and self.t[k].val == 'const':
            k += 1
        if k >= j or self.t[k].kind != 'id':
            return None
        nk = k + 1
        if nk < j and not (self.t[nk].kind == 'op' and self.t[nk].val in ('=', '{', '(', '[', ',', ';')):
            return None
        return self.text(tstart, k).replace(' ', ''), k

    def parse_simple(self, i, j):
        if i >= j:
            return None
        d = self.try_decl(i, j)
        if d is not None:
            type_text, k = d
            name = self.t[k].val
            k += 1
            init = None
            init_kind = None
            if k < j:
                if self.is_op(k, '='):
                    init = self.parse_expr(k + 1, j)
                    init_kind = 'assign'
                elif self.is_op(k, '{'):
                    e = self.match_close(k)
                    init = self.parse_expr(k, e + 1)
                    init_kind = 'brace'
                elif self.is_op(k, '('):
                    e = self.match_close(k)
                    args = [self.parse_expr(a, b) for a, b in self.split_top(k + 1, e)]
                    init = Node('brace', k, e + 1, items=args)
                    init_kind = 'paren'
                elif self.is_op(k, '['):
                    init_kind = 'array'
                    e = self.match_close(k)
                    if self.is_op(e + 1, '{'):
                        e2 = self.match_close(e + 1)
                        init = self.parse_expr(e + 1, e2 + 1)
            return Node('decl', i, j, type=type_text, name=name, init=init, init_kind=init_kind)
        return Node('expr', i, j, expr=self.parse_expr(i, j))

    # ---- expressions (Pratt)
    BINARY = {
        '*': 13, '/': 13, '%': 13,
        '+': 12, '-': 12,
        '<<': 11, '>>': 11,
        '<': 10, '>': 10, '<=': 10, '>=': 10,
        '==': 9, '!=': 9,
        '&': 8, '^': 7, '|': 6,
        '&&': 5, '||': 4,
        '?': 3,
        '=': 2, '+=': 2, '-=': 2, '*=': 2, '/=': 2, '%=': 2, '&=': 2, '|=': 2, '^=': 2, '<<=': 2, '>>=': 2,
        ',': 1,
    }

    def parse_expr(self, i, j):
        if i >= j:
            return Node('empty', i, j)
        node, k = self.expr(i, j, 0)
        if k != j:
            return Node('opaque', i, j, text=self.text(i, j))
        return node

    def expr(self, i, j, minp):
        left, k = self.unary(i, j)
        while k < j:
            tk = self.t[k]
            if tk.kind != 'op' or tk.val not in self.BINARY:
                break
            p = self.BINARY[tk.val]
            if p < minp:
                break
            if tk.val == '?':
                a, k2 = self.expr(k + 1, j, 0)
                if not self.is_op(k2, ':'):
                    raise SyntaxError('bad ternary')
                b, k3 = self.expr(k2 + 1, j, 3)
                left = Node('ternary', left.start, k3, cond=left, a=a, b=b)
                k = k3
                continue
            if p == 2:  # right assoc
                right, k2 = self.expr(k + 1, j, p)
                left = Node('assign', left.start, k2, op=tk.val, target=left, value=right)
            else:
                right, k2 = self.expr(k + 1, j, p + 1)
                left = Node('bin', left.start, k2, op=tk.val, a=left, b=right)
            k = k2
        return left, k

    def unary(self, i, j):
        tk = self.t[i]
        if tk.kind == 'op' and tk.val in ('!', '-', '+', '~', '&', '*', '++', '--'):
            operand, k = self.unary(i + 1, j)
            return Node('unary', i, k, op=tk.val, a=operand), k
        if tk.kind == 'id' and tk.val == 'new':
            operand, k = self.unary(i + 1, j)
            return Node('new', i, k, a=operand), k
        if tk.kind == 'id' and tk.val == 'sizeof':
            operand, k = self.unary(i + 1, j)
            return Node('opaque', i, k, text=self.text(i, k)), k
        # C-style cast: ( type ) expr
        if tk.kind == 'op' and tk.val == '(':
            e = self.match_close(i)
            inner = self.t[i + 1:e]
            if inner and all(t.kind == 'id' or (t.kind == 'op' and t.val in ('::', '*', '&', '<', '>')) for t in inner) \
                    and inner[0].val in ('int', 'double', 'float', 'size_t', 'bool', 'unsigned', 'long', 'void',
                                         'char', 'short', 'std', 'wxString', 'const') \
                    and e + 1 < j and not (self.t[e + 1].kind == 'op' and self.t[e + 1].val in
                                           (')', ';', ',', '+', '-', '*', '/', '==', '!=', '&&', '||', '?', ':', '.', '->', ']')):
                operand, k = self.unary(e + 1, j)
                return Node('cast', i, k, type=self.text(i + 1, e), a=operand), k
        return self.postfix(i, j)

    def postfix(self, i, j):
        node, k = self.primary(i, j)
        while k < j:
            tk = self.t[k]
            if tk.kind != 'op':
                break
            v = tk.val
            if v == '(':
                e = self.match_close(k)
                args = [self.parse_expr(a, b) for a, b in self.split_top(k + 1, e)]
                node = Node('call', node.start, e + 1, fn=node, args=args)
                k = e + 1
            elif v == '{' and node.kind == 'name':
                e = self.match_close(k)
                args = [self.parse_expr(a, b) for a, b in self.split_top(k + 1, e)]
                node = Node('construct', node.start, e + 1, type=node.name, args=args)
                k = e + 1
            elif v in ('.', '->'):
                nm = self.t[k + 1]
                k2 = k + 2
                ta = self.try_template_args(k2, j)
                if ta is not None:
                    k2 = ta
                node = Node('member', node.start, k2, obj=node, attr=nm.val, arrow=(v == '->'))
                k = k2
            elif v == '[':
                e = self.match_close(k)
                idx = self.parse_expr(k + 1, e)
                node = Node('index', node.start, e + 1, obj=node, idx=idx)
                k = e + 1
            elif v in ('++', '--'):
                node = Node('postinc', node.start, k + 1, op=v, a=node)
                k += 1
            else:
                break
        return node, k

    def primary(self, i, j):
        tk = self.t[i]
        if tk.kind == 'str':
            s = tk.val
            k = i + 1
            while k < j and self.t[k].kind == 'str':
                s += self.t[k].val
                k += 1
            return Node('lit', i, k, value=s), k
        if tk.kind == 'chr':
            return Node('lit', i, i + 1, value=tk.val), i + 1
        if tk.kind == 'num':
            txt = tk.val.rstrip('uUlLfF') if not tk.val.lower().startswith('0x') else tk.val.rstrip('uUlL')
            if re.fullmatch(r'0[xX][0-9a-fA-F]+', txt):
                val = int(txt, 16)
            elif re.fullmatch(r'\d+', txt):
                val = int(txt)
            else:
                val = float(txt)
            return Node('lit', i, i + 1, value=val), i + 1
        if tk.kind == 'op':
            if tk.val == '(':
                e = self.match_close(i)
                inner = self.parse_expr(i + 1, e)
                return Node('paren', i, e + 1, a=inner), e + 1
            if tk.val == '{':
                e = self.match_close(i)
                items = [self.parse_expr(a, b) for a, b in self.split_top(i + 1, e)]
                return Node('brace', i, e + 1, items=items), e + 1
            if tk.val == '[':
                return self.lambda_expr(i, j)
            if tk.val == '::':
                node, k = self.primary(i + 1, j)
                return node, k
        if tk.kind == 'id':
            if tk.val == 'true':
                return Node('lit', i, i + 1, value=True), i + 1
            if tk.val == 'false':
                return Node('lit', i, i + 1, value=False), i + 1
            if tk.val == 'nullptr':
                return Node('lit', i, i + 1, value=None), i + 1
            if tk.val == 'this':
                return Node('name', i, i + 1, name='this'), i + 1
            # wide / utf8 string prefixes already handled by tokenizer
            parts = [tk.val]
            k = i + 1
            while True:
                ta = self.try_template_args(k, j)
                if ta is not None:
                    k = ta
                if self.is_op(k, '::') and self.peek(k + 1) is not None and self.t[k + 1].kind == 'id':
                    parts.append(self.t[k + 1].val)
                    k += 2
                    continue
                break
            return Node('name', i, k, name='::'.join(parts)), k
        raise SyntaxError('unexpected token %r in %r' % (tk.val, self.text(i, min(j, i + 12))))

    def lambda_expr(self, i, j):
        ce = self.match_close(i)
        k = ce + 1
        params = []
        if self.is_op(k, '('):
            pe = self.match_close(k)
            params = self.parse_params(k + 1, pe)
            k = pe + 1
        while k < j and not self.is_op(k, '{'):
            k += 1  # mutable, -> ret type, noexcept
        be = self.match_close(k)
        body = Node('block', k, be + 1, body=self.parse_block_items(k + 1, be))
        return Node('lambda', i, be + 1, params=params, body=body, body_text=self.text(k, be + 1)), be + 1

    def parse_params(self, i, j):
        params = []
        for a, b in self.split_top(i, j):
            eq = None
            depth = 0
            for q in range(a, b):
                t2 = self.t[q]
                if t2.kind == 'op':
                    if t2.val in ('(', '[', '{', '<'):
                        depth += 1
                    elif t2.val in (')', ']', '}', '>'):
                        depth -= 1
                    elif t2.val == '=' and depth == 0:
                        eq = q
                        break
            end = eq if eq is not None else b
            name = None
            for q in range(end - 1, a - 1, -1):
                if self.t[q].kind == 'id':
                    name = self.t[q].val
                    break
            default = self.parse_expr(eq + 1, b) if eq is not None else None
            if name == 'void' and end - a == 1:
                continue
            params.append((name, default))
        return params


# --------------------------------------------------------------------------------------------
# Source index: function definitions
# --------------------------------------------------------------------------------------------


class Source:
    def __init__(self, path):
        with open(path, encoding='utf-8') as f:
            raw = f.read()
        self.path = path
        self.src = preprocess(raw)
        self.toks = tokenize(self.src)
        self.parser = Parser(self.toks, self.src)
        self.functions = {}  # qualified name -> (params range, body range)
        self.index_functions()

    def index_functions(self):
        t = self.toks
        p = self.parser
        i = 0
        n = len(t)
        while i < n:
            tk = t[i]
            if tk.kind == 'id' and tk.val == 'namespace':
                k = i + 1
                while k < n and not (t[k].kind == 'op' and t[k].val in ('{', ';', '=')):
                    k += 1
                if k < n and t[k].val == '{':
                    i = k + 1
                    continue
                i = k + 1
                continue
            if tk.kind == 'op' and tk.val == '{':
                # some initializer / class body at namespace level: skip
                i = p.match_close(i) + 1
                continue
            if tk.kind == 'op' and tk.val == '(' and i > 0 and t[i - 1].kind == 'id' \
                    and t[i - 1].val not in KEYWORD_STMTS and t[i - 1].val not in NOT_TYPES:
                # collect qualified name backwards
                k = i - 1
                parts = [t[k].val]
                while k >= 2 and t[k - 1].kind == 'op' and t[k - 1].val == '::' and t[k - 2].kind == 'id':
                    parts.insert(0, t[k - 2].val)
                    k -= 2
                prev = t[k - 1] if k > 0 else None
                if prev is not None and prev.kind == 'op' and prev.val in ('.', '->', '=', ',', '(', '!', '&&', '||', '+', '<<', 'return'):
                    i = p.match_close(i) + 1
                    continue
                pe = p.match_close(i)
                q = pe + 1
                while q < n and t[q].kind == 'id' and t[q].val in ('const', 'override', 'noexcept', 'final'):
                    q += 1
                if q < n and t[q].kind == 'op' and t[q].val == ':' :
                    # constructor initializer list: skip to '{'
                    while q < n and not (t[q].kind == 'op' and t[q].val == '{'):
                        q += 1
                if q < n and t[q].kind == 'op' and t[q].val == '{':
                    be = p.match_close(q)
                    qname = '::'.join(parts)
                    self.functions.setdefault(qname, (i + 1, pe, q, be))
                    i = be + 1
                    continue
                i = pe + 1
                continue
            i += 1

    def get(self, qname):
        f = self.functions.get(qname)
        if f is None:
            return None
        a, b, q, be = f
        params = self.parser.parse_params(a, b)
        body = Node('block', q, be + 1, body=self.parser.parse_block_items(q + 1, be))
        text = self.parser.text(q, be + 1)
        return params, body, text


# --------------------------------------------------------------------------------------------
# Interpreter values
# --------------------------------------------------------------------------------------------


class Unknown:
    __slots__ = ('text',)

    def __init__(self, text):
        self.text = text

    def __repr__(self):
        return 'Unknown(%s)' % self.text


class EnumConst:
    __slots__ = ('name',)

    def __init__(self, name):
        self.name = name

    def __eq__(self, o):
        return isinstance(o, EnumConst) and o.name == self.name

    def __hash__(self):
        return hash(self.name)


class Lambda:
    def __init__(self, params, body, env, body_text, owner_class):
        self.params, self.body, self.env, self.body_text = params, body, env, body_text
        self.owner_class = owner_class


class Obj:
    """Generic mutable object (Page / Group / Line / Option / unknown struct)."""

    def __init__(self, kind, **kw):
        self.kind = kind
        self.attrs = dict(kw)


class ListVal:
    def __init__(self, items):
        self.items = list(items)


class Iter:
    def __init__(self, pos):
        self.pos = pos


class Signal(Exception):
    pass


class ReturnSig(Signal):
    def __init__(self, value):
        self.value = value


class BreakSig(Signal):
    pass


class ContinueSig(Signal):
    pass


class Env:
    def __init__(self, parent=None):
        self.vars = {}
        self.parent = parent

    def lookup(self, name):
        e = self
        while e is not None:
            if name in e.vars:
                return e, e.vars[name]
            e = e.parent
        return None, None

    def define(self, name, value):
        self.vars[name] = value

    def root(self):
        e = self
        while e.parent is not None:
            e = e.parent
        return e


BUILD_TOKENS = ('new_optgroup', 'append_single_option_line', 'append_line', 'add_options_page', 'append_option',
                'get_option', 'create_single_option_line')


def is_truthy(v):
    if isinstance(v, Unknown):
        return v
    if isinstance(v, bool):
        return v
    if isinstance(v, (int, float)):
        return v != 0
    if v is None:
        return False
    return True


def neg_text(t):
    t = t.strip()
    if t.startswith('!') and not re.search(r'[&|=<>?]', t):
        return t[1:].strip()
    if re.fullmatch(r'[\w:.\->()\[\]"]+', t) and not t.startswith('('):
        return '!' + t
    if t.startswith('(') and t.endswith(')') and balanced_outer(t):
        return '!' + t
    return '!(' + t + ')'


def balanced_outer(t):
    depth = 0
    for idx, c in enumerate(t):
        if c == '(':
            depth += 1
        elif c == ')':
            depth -= 1
            if depth == 0 and idx != len(t) - 1:
                return False
    return True


def paren(t):
    if re.search(r'\s(&&|\|\|)\s', t) and not (t.startswith('(') and balanced_outer(t)):
        return '(' + t + ')'
    return t


class Interp:
    def __init__(self, sources, options, enums, constants, notes):
        self.sources = sources  # list of Source, searched in order
        self.options = options or {}
        self.enums = enums
        self.constants = constants
        self.notes = notes
        self.cond = []  # stack of residual condition strings
        self.pages = ListVal([])
        self.depth = 0
        self.cls = None
        self.symbols = {}
        self.pinned = set()
        self.template_loop_vars = []
        self.budget = 2000000
        self.used_conditions = set()

    # ---------------- helpers
    def text(self, node):
        return self.cur_parser.text(node.start, node.end)

    def note(self, msg):
        if msg not in self.notes:
            self.notes.append(msg)

    def find_function(self, name, cls):
        cands = []
        if cls:
            cands.append(cls + '::' + name)
            if cls != 'Tab':
                cands.append('Tab::' + name)
        cands.append(name)
        for qn in cands:
            for s in self.sources:
                if qn in s.functions:
                    return s, qn
        return None, None

    # ---------------- statements
    def run_block(self, stmts, env):
        for st in stmts:
            self.exec(st, env)

    def exec(self, st, env):
        self.budget -= 1
        if self.budget <= 0:
            raise RuntimeError('interpreter budget exhausted')
        k = st.kind
        if k == 'block':
            self.run_block(st.body, Env(env))
        elif k == 'expr':
            self.eval(st.expr, env)
        elif k == 'decl':
            self.exec_decl(st, env)
        elif k == 'if':
            c = is_truthy(self.eval(st.cond, env))
            if isinstance(c, Unknown):
                ctext = self.residual(st.cond, env)
                self.cond.append(ctext)
                try:
                    if st.then is not None:
                        self.exec(st.then, Env(env))
                finally:
                    self.cond.pop()
                if st.els is not None:
                    self.cond.append(neg_text(ctext))
                    try:
                        self.exec(st.els, Env(env))
                    finally:
                        self.cond.pop()
            elif c:
                if st.then is not None:
                    self.exec(st.then, Env(env))
            elif st.els is not None:
                self.exec(st.els, Env(env))
        elif k == 'rangefor':
            rng = self.eval(st.rng, env)
            items = None
            if isinstance(rng, ListVal):
                items = rng.items
            elif isinstance(rng, list):
                items = rng
            if items is None:
                if self.contains_build(st.body):
                    self.note('range-for over non-evaluable range skipped: for (%s : %s)' % (st.var, self.text(st.rng)))
                return
            for it in list(items):
                e2 = Env(env)
                e2.define(st.var, it)
                try:
                    self.exec(st.body, e2)
                except BreakSig:
                    break
                except ContinueSig:
                    continue
        elif k == 'for':
            e2 = Env(env)
            if st.init is not None:
                self.exec(st.init, e2)
            loop_var = st.init.name if st.init is not None and st.init.kind == 'decl' else None
            is_template = bool(loop_var and 'extruder' in loop_var)
            if is_template:
                self.template_loop_vars.append(loop_var)
            try:
                self.run_for(st, e2)
            finally:
                if is_template:
                    self.template_loop_vars.pop()
        elif k == 'switch':
            self.run_switch(st, env)
        elif k in ('case', 'default'):
            pass
        elif k == 'return':
            raise ReturnSig(self.eval(st.expr, env) if st.expr is not None else None)
        elif k == 'break':
            raise BreakSig()
        elif k == 'continue':
            raise ContinueSig()
        elif k == 'unknown':
            if any(tok in st.text for tok in BUILD_TOKENS):
                self.note('unparsed statement: %s' % st.text[:200])

    def run_for(self, st, e2):
        count = 0
        while True:
            c = True if st.cond is None else is_truthy(self.eval(st.cond, e2))
            if isinstance(c, Unknown):
                self.note('C-style for loop with non-evaluable condition executed once: %s' % self.text(st.cond))
                c = count == 0
            if not c:
                break
            try:
                self.exec(st.body, Env(e2))
            except BreakSig:
                break
            except ContinueSig:
                pass
            if st.step is not None:
                self.eval(st.step, e2)
            count += 1
            if count > 1000:
                raise RuntimeError('loop too long')

    def run_switch(self, st, env):
        val = self.eval(st.expr, env)
        body = st.body.body if st.body.kind == 'block' else [st.body]
        start = None
        for idx, s2 in enumerate(body):
            if s2.kind == 'case':
                cv = self.eval(s2.expr, env)
                if self.equal(val, cv) is True:
                    start = idx
                    break
        if start is None:
            for idx, s2 in enumerate(body):
                if s2.kind == 'default':
                    start = idx
                    break
        if start is None:
            return
        e2 = Env(env)
        try:
            for s2 in body[start:]:
                if s2.kind in ('case', 'default'):
                    continue
                self.exec(s2, e2)
        except BreakSig:
            pass

    def contains_build(self, node):
        txt = self.text(node)
        return any(tok in txt for tok in BUILD_TOKENS)

    def exec_decl(self, st, env):
        ty = st.type
        val = None
        if st.init is not None:
            if st.init_kind in ('brace', 'paren') or (st.init_kind == 'assign' and st.init.kind == 'brace'):
                args = [self.eval(a, env) for a in st.init.items]
                val = self.construct(ty, args, st)
            else:
                val = self.eval(st.init, env)
        else:
            val = self.construct(ty, [], st)
        if isinstance(val, Unknown):
            if st.init is not None:
                self.symbols[st.name] = self.text(st.init)
            val = Unknown(st.name)
        env.define(st.name, val)

    def construct(self, ty, args, node):
        base = re.sub(r'^(const|static|constexpr)+', '', ty).rstrip('&*')
        base_simple = base.split('::')[-1]
        if base_simple == 'Line':
            return self.make_line(args)
        if base.startswith('std::vector') or base.startswith('std::array') or base.startswith('std::initializer_list') \
                or base.startswith('std::set'):
            return ListVal(args)
        if base_simple in ('string', 'wxString'):
            if not args:
                return ''
            return args[0]
        if base_simple == 'ConfigOptionDef':
            return Obj('def')
        if base_simple in ('int', 'size_t', 'double', 'float', 'bool', 'auto', 'long'):
            return args[0] if args else 0
        if len(args) == 1:
            return args[0]
        return Unknown(ty)

    # ---------------- layout objects
    def cond_copy(self):
        return list(self.cond)

    def make_page(self, title, icon, extruder):
        # `is_extruder_pages` only means "not appended to m_pages"; real per-extruder pages are the ones
        # built inside the `for (auto extruder_idx = ...)` loop of build_unregular_pages().
        pg = Obj('page', title=title, icon=icon, groups=[], conds=self.cond_copy(),
                 extruder_page=bool(self.template_loop_vars))
        return pg

    def make_group(self, page, title, icon):
        g = Obj('group', title=title, icon=icon, lines=[], conds=self.cond_copy(), page=page)
        page.attrs['groups'].append(g)
        return g

    def make_line(self, args):
        label = args[0] if len(args) > 0 else None
        tooltip = args[1] if len(args) > 1 else None
        return Obj('line', label=self.as_text(label), tooltip=self.as_text(tooltip), path=None, options=[],
                   widget=None, conds=self.cond_copy(), single=False, flags={})

    def as_text(self, v):
        if v is None:
            return None
        if isinstance(v, str):
            return v
        if isinstance(v, Unknown):
            return None
        return str(v)

    def make_option(self, key, index, synthetic=False):
        if isinstance(index, Unknown):
            index = 0
        if isinstance(index, bool):
            index = int(index)
        if index == -1:
            index = None
        if isinstance(key, Unknown):
            self.note('option with non-evaluable key: %s' % key.text)
            key = '<%s>' % key.text
        return Obj('option', key=key, index=index, label=None, sidetext=None, overrides={}, synthetic=synthetic)

    def single_option_line(self, opt, path, subline=False):
        ln = self.make_line([None, None])
        ln.attrs['single'] = True
        ln.attrs['path'] = self.as_text(path) or None
        if subline is True:
            ln.attrs['flags']['subline'] = True
        o = copy.deepcopy(opt)
        o.attrs['conds'] = self.cond_copy()
        ln.attrs['options'].append(o)
        return ln

    def append_line(self, group, line):
        if not isinstance(group, Obj) or group.kind != 'group':
            self.note('append_line on non-group')
            return
        ln = copy.deepcopy(line) if isinstance(line, Obj) else None
        if ln is None or ln.kind != 'line':
            self.note('append_line with non-line value')
            return
        ln.attrs['append_conds'] = self.cond_copy()
        group.attrs['lines'].append(ln)

    # ---------------- expression evaluation
    def residual(self, node, env):
        """Residual (partially evaluated) C++ text of a boolean condition."""
        k = node.kind
        if k == 'paren':
            r = self.residual(node.a, env)
            return r
        if k == 'bin' and node.op in ('&&', '||'):
            a = is_truthy(self.eval(node.a, env))
            b = is_truthy(self.eval(node.b, env))
            if node.op == '&&':
                if a is False or b is False:
                    return 'false'
                if a is True:
                    return self.residual(node.b, env) if isinstance(b, Unknown) else 'true'
                if b is True:
                    return self.residual(node.a, env)
                return paren(self.residual(node.a, env)) + ' && ' + paren(self.residual(node.b, env))
            else:
                if a is True or b is True:
                    return 'true'
                if a is False:
                    return self.residual(node.b, env)
                if b is False:
                    return self.residual(node.a, env)
                return self.residual(node.a, env) + ' || ' + self.residual(node.b, env)
        if k == 'unary' and node.op == '!':
            return neg_text(self.residual(node.a, env))
        v = self.eval(node, env)
        if isinstance(v, Unknown) and k == 'name':
            return v.text
        return self.text(node)

    def equal(self, a, b):
        if isinstance(a, Unknown) or isinstance(b, Unknown):
            return Unknown('?')
        if isinstance(a, EnumConst) and isinstance(b, int) and not isinstance(b, bool):
            av = self.enums.get(a.name)
            return Unknown('?') if av is None else av == b
        if isinstance(b, EnumConst) and isinstance(a, int) and not isinstance(a, bool):
            return self.equal(b, a)
        return a == b

    def eval(self, node, env):
        k = node.kind
        if k == 'lit':
            return node.value
        if k == 'empty':
            return None
        if k == 'opaque':
            return Unknown(node.text)
        if k == 'paren':
            return self.eval(node.a, env)
        if k == 'name':
            return self.eval_name(node.name, env)
        if k == 'brace':
            return ListVal([self.eval(x, env) for x in node.items])
        if k == 'construct':
            args = [self.eval(x, env) for x in node.args]
            return self.construct(node.type, args, node)
        if k == 'lambda':
            return Lambda(node.params, node.body, env, node.body_text, self.cls)
        if k == 'cast':
            return self.eval(node.a, env)
        if k == 'new':
            return Unknown(self.text(node))
        if k == 'ternary':
            c = is_truthy(self.eval(node.cond, env))
            if isinstance(c, Unknown):
                return Unknown(self.text(node))
            return self.eval(node.a if c else node.b, env)
        if k == 'unary':
            v = self.eval(node.a, env)
            if node.op == '!':
                t = is_truthy(v)
                return Unknown(self.text(node)) if isinstance(t, Unknown) else (not t)
            if node.op == '-':
                return -v if isinstance(v, (int, float)) and not isinstance(v, bool) else Unknown(self.text(node))
            if node.op in ('&', '*', '+'):
                return v
            if node.op in ('++', '--'):
                return self.incr(node.a, env, 1 if node.op == '++' else -1)
            return Unknown(self.text(node))
        if k == 'postinc':
            return self.incr(node.a, env, 1 if node.op == '++' else -1)
        if k == 'bin':
            return self.eval_bin(node, env)
        if k == 'assign':
            return self.eval_assign(node, env)
        if k == 'member':
            obj = self.eval(node.obj, env)
            return self.get_attr(obj, node.attr, node)
        if k == 'index':
            obj = self.eval(node.obj, env)
            idx = self.eval(node.idx, env)
            if isinstance(obj, ListVal) and isinstance(idx, int) and 0 <= idx < len(obj.items):
                return obj.items[idx]
            return Unknown(self.text(node))
        if k == 'call':
            return self.eval_call(node, env)
        return Unknown(self.text(node))

    def incr(self, target, env, d):
        v = self.eval(target, env)
        if isinstance(v, int) and not isinstance(v, bool):
            self.assign_to(target, v + d, env)
            return v + d
        return Unknown(self.text(target))

    def eval_name(self, name, env):
        _, v = env.lookup(name)
        if _ is not None:
            return v
        if name in self.constants:
            return self.constants[name]
        if name in ('std::string::npos', 'wxString::npos', 'npos', 'wxNOT_FOUND'):
            return -1
        if name in self.enums:
            return self.enums[name]
        if '::' in name:
            return EnumConst(name)
        return Unknown(name)

    def eval_bin(self, node, env):
        op = node.op
        if op == '&&':
            a = is_truthy(self.eval(node.a, env))
            if a is False:
                return False
            b = is_truthy(self.eval(node.b, env))
            if a is True:
                return b if not isinstance(b, Unknown) else Unknown(self.text(node))
            if b is False:
                return False
            return Unknown(self.text(node))
        if op == '||':
            a = is_truthy(self.eval(node.a, env))
            if a is True:
                return True
            b = is_truthy(self.eval(node.b, env))
            if a is False:
                return b if not isinstance(b, Unknown) else Unknown(self.text(node))
            if b is True:
                return True
            return Unknown(self.text(node))
        a = self.eval(node.a, env)
        b = self.eval(node.b, env)
        if op in ('==', '!='):
            r = self.equal(a, b)
            if isinstance(r, Unknown):
                return Unknown(self.text(node))
            return r if op == '==' else (not r)
        if isinstance(a, Unknown) or isinstance(b, Unknown):
            return Unknown(self.text(node))
        if op == '%' and isinstance(a, Obj) and a.kind == 'format':
            a.attrs['args'].append(b)
            return a
        if op == '+':
            if isinstance(a, Iter) and isinstance(b, int):
                return Iter(a.pos + b)
            if isinstance(a, str) and isinstance(b, str):
                return a + b
            if isinstance(a, (int, float)) and isinstance(b, (int, float)):
                return a + b
            return Unknown(self.text(node))
        try:
            if op == '-':
                if isinstance(a, Iter) and isinstance(b, int):
                    return Iter(a.pos - b)
                return a - b
            if op == '*':
                return a * b
            if op == '/':
                return a // b if isinstance(a, int) and isinstance(b, int) else a / b
            if op == '<':
                return a < b
            if op == '>':
                return a > b
            if op == '<=':
                return a <= b
            if op == '>=':
                return a >= b
        except TypeError:
            pass
        return Unknown(self.text(node))

    def assign_to(self, target, value, env):
        if target.kind == 'name':
            name = target.name
            if name in self.pinned:
                return
            e, _ = env.lookup(name)
            if isinstance(value, Unknown):
                self.symbols.setdefault(name, value.text)
                value = Unknown(name)
            if e is None:
                env.root().define(name, value)
            else:
                cur = e.vars[name]
                if isinstance(value, ListVal) and isinstance(cur, Obj) and cur.kind == 'line':
                    value = self.make_line(value.items)
                e.vars[name] = value
            return
        if target.kind == 'member':
            obj = self.eval(target.obj, env)
            self.set_attr(obj, target.attr, value, target)
            return
        # index / deref targets: ignored

    def eval_assign(self, node, env):
        value = self.eval(node.value, env)
        if node.op != '=':
            cur = self.eval(node.target, env)
            if isinstance(cur, (int, float)) and isinstance(value, (int, float)) and node.op in ('+=', '-='):
                value = cur + value if node.op == '+=' else cur - value
            else:
                value = Unknown(self.text(node))
        if node.target.kind == 'name' and isinstance(value, ListVal):
            e, cur = env.lookup(node.target.name)
            if isinstance(cur, Obj) and cur.kind == 'line':
                value = self.make_line(value.items)
        self.assign_to(node.target, value, env)
        return value

    # ---------------- attributes
    def get_attr(self, obj, attr, node):
        if isinstance(obj, Obj):
            if obj.kind == 'option' and attr == 'opt':
                return Obj('optview', option=obj)
            if obj.kind == 'optview':
                opt = obj.attrs['option']
                if attr in ('label', 'sidetext') and opt.attrs.get(attr) is not None:
                    return opt.attrs[attr]
                if attr in opt.attrs['overrides']:
                    return opt.attrs['overrides'][attr]
                od = self.options.get(opt.attrs['key'])
                if od is not None and attr in od:
                    v = od[attr]
                    return '' if v is None else v
                return Unknown(self.text(node))
            if obj.kind == 'page' and attr == 'm_optgroups':
                return ListVal(obj.attrs['groups'])
            return obj.attrs.get(attr, Unknown(self.text(node)))
        if isinstance(obj, ListVal):
            return Obj('boundmethod', target=obj, name=attr)
        if isinstance(obj, str):
            return Obj('boundmethod', target=obj, name=attr)
        return Unknown(self.text(node))

    def set_attr(self, obj, attr, value, node):
        if not isinstance(obj, Obj):
            return
        if obj.kind == 'optview':
            opt = obj.attrs['option']
            if attr in ('label', 'sidetext'):
                opt.attrs[attr] = self.as_text(value)
            else:
                if isinstance(value, Unknown):
                    value = value.text
                if isinstance(value, bool):
                    pass
                opt.attrs['overrides'][attr] = value
            return
        if obj.kind == 'line':
            if attr == 'label_path':
                obj.attrs['path'] = self.as_text(value) or None
            elif attr == 'widget':
                obj.attrs['widget'] = self.widget_name(value)
            elif attr == 'near_label_widget':
                nm = 'checkbox' if isinstance(value, Lambda) and 'wxCheckBox' in value.body_text else (
                    self.widget_name(value) or 'custom')
                obj.attrs['flags']['near_label_widget'] = nm
            elif attr in ('multi_nozzle_auto', 'nozzle_diameter_mirror', 'full_width', 'subline'):
                if value is True or value == 1:
                    obj.attrs['flags'][attr] = True
            else:
                obj.attrs.setdefault('other', {})[attr] = value
            return
        obj.attrs[attr] = value

    def widget_name(self, value):
        if isinstance(value, Lambda):
            bt = value.body_text
            m = re.search(r'compatible_widget_create\s*\(\s*\w+\s*,\s*m_(\w+)', bt)
            if m:
                return m.group(1)
            m = re.search(r'\bcreate_(\w+?)_widget\b', bt)
            if m:
                return m.group(1)
            m = re.search(r'\b(\w+?)_widget\w*\s*\(', bt)
            if m:
                return m.group(1)
            return 'custom'
        if isinstance(value, Obj) and value.kind == 'function_ref':
            return value.attrs['name']
        return None

    # ---------------- calls
    def eval_args(self, node, env):
        return [self.eval(a, env) for a in node.args]

    def eval_call(self, node, env):
        fn = node.fn
        if fn.kind == 'member':
            recv = self.eval(fn.obj, env)
            return self.call_method(recv, fn.attr, node, env)
        if fn.kind == 'name':
            name = fn.name
            short = name.split('::')[-1]
            # template casts
            if short in ('static_cast', 'dynamic_cast', 'const_cast', 'reinterpret_cast', 'int', 'double', 'size_t',
                         'float', 'bool'):
                args = self.eval_args(node, env)
                return args[0] if args else None
            if name in ('L', '_L', '_', '_u8L', 'wxString::FromUTF8', 'from_u8', 'into_u8', 'wxString',
                        'std::string', '_utf8', 'wxString::FromAscii'):
                args = self.eval_args(node, env)
                return args[0] if args else ''
            if name in ('wxString::Format', 'format', 'boost::format'):
                args = self.eval_args(node, env)
                if name == 'boost::format':
                    return Obj('format', fmt=args[0], args=[])
                return self.cformat(args, node)
            if short in ('Line',):
                return self.make_line(self.eval_args(node, env))
            if short == 'Option':
                args = self.eval_args(node, env)
                return self.make_option(args[1], None, synthetic=True)
            if name == 'add_options_page':
                args = self.eval_args(node, env)
                title = self.as_text(args[0])
                icon = self.as_text(args[1]) if len(args) > 1 else None
                extruder = bool(args[2]) if len(args) > 2 and args[2] is True else False
                pg = self.make_page(title, icon, extruder)
                if not extruder:
                    pg.attrs['append_conds'] = self.cond_copy()
                    self.pages.items.append(pg)
                return pg
            if name == 'append':
                args = self.eval_args(node, env)
                if len(args) == 2 and isinstance(args[0], ListVal) and isinstance(args[1], ListVal):
                    args[0].items.extend(args[1].items)
                return None
            # lambda in scope
            e, v = env.lookup(name)
            if isinstance(v, Lambda):
                return self.call_lambda(v, self.eval_args(node, env))
            # function definition in the sources
            return self.call_function(name, node, env)
        if fn.kind in ('paren', 'lambda'):
            v = self.eval(fn, env)
            if isinstance(v, Lambda):
                return self.call_lambda(v, self.eval_args(node, env))
        return Unknown(self.text(node))

    def cformat(self, args, node):
        if not args or not isinstance(args[0], str):
            return Unknown(self.text(node))
        fmt = args[0]
        rest = list(args[1:])
        if any(isinstance(a, Unknown) for a in rest):
            return Unknown(self.text(node))
        try:
            return re.sub(r'%[-+ #0]*\d*(?:\.\d+)?[sdifgu]', lambda m: str(rest.pop(0)), fmt)
        except IndexError:
            return Unknown(self.text(node))

    def call_lambda(self, lam, args):
        e = Env(lam.env)
        for idx, (pname, default) in enumerate(lam.params):
            if idx < len(args):
                e.define(pname, args[idx])
            elif default is not None:
                e.define(pname, self.eval(default, lam.env))
            else:
                e.define(pname, Unknown(pname))
        self.depth += 1
        try:
            self.run_block(lam.body.body, e)
        except ReturnSig as r:
            return r.value
        finally:
            self.depth -= 1
        return None

    def call_function(self, name, node, env):
        src, qn = self.find_function(name.split('::')[-1] if '::' not in name else name, self.cls)
        if src is None and '::' in name:
            src, qn = self.find_function(name.split('::')[-1], self.cls)
        if src is None:
            return Unknown(self.text(node))
        f = src.functions[qn]
        body_text = src.parser.text(f[2], f[3] + 1)
        from_tab = os.path.basename(src.path) == 'Tab.cpp'
        if from_tab and not any(tok in body_text for tok in BUILD_TOKENS):
            return Unknown(self.text(node))
        if self.depth > 25:
            self.note('recursion limit reached calling %s' % qn)
            return Unknown(self.text(node))
        args = self.eval_args(node, env)
        params, body, _ = src.get(qn)
        e = Env(self.global_env)
        prev_parser = self.cur_parser
        prev_cls = self.cls
        self.cur_parser = src.parser
        if '::' in qn:
            self.cls = qn.split('::')[0]
        for idx, (pname, default) in enumerate(params):
            if idx < len(args):
                e.define(pname, args[idx])
            elif default is not None:
                e.define(pname, self.eval(default, e))
            else:
                e.define(pname, Unknown(pname))
        self.depth += 1
        try:
            self.run_block(body.body, e)
        except ReturnSig as r:
            return r.value
        finally:
            self.depth -= 1
            self.cur_parser = prev_parser
            self.cls = prev_cls
        return None

    def call_method(self, recv, name, node, env):
        if isinstance(recv, Obj):
            kind = recv.kind
            if kind == 'page':
                if name == 'new_optgroup':
                    args = self.eval_args(node, env)
                    title = self.as_text(args[0]) if args else ''
                    icon = self.as_text(args[1]) if len(args) > 1 else None
                    return self.make_group(recv, title, icon or None)
                if name == 'title':
                    return recv.attrs['title']
                if name == 'clear':
                    return None
                return Unknown(self.text(node))
            if kind == 'group':
                if name == 'get':
                    return recv
                if name == 'get_option':
                    args = self.eval_args(node, env)
                    return self.make_option(args[0], args[1] if len(args) > 1 else -1)
                if name in ('append_single_option_line', 'create_single_option_line'):
                    args = self.eval_args(node, env)
                    a0 = args[0]
                    if isinstance(a0, Obj) and a0.kind == 'option':
                        opt = a0
                        path = args[1] if len(args) > 1 else None
                        subline = args[2] if len(args) > 2 else False
                    else:
                        idx = args[2] if len(args) > 2 else -1
                        opt = self.make_option(a0, idx)
                        path = args[1] if len(args) > 1 else None
                        subline = args[3] if len(args) > 3 else False
                    ln = self.single_option_line(opt, path, subline)
                    if name == 'append_single_option_line':
                        self.append_line(recv, ln)
                        return None
                    return ln
                if name == 'append_line':
                    args = self.eval_args(node, env)
                    self.append_line(recv, args[0])
                    return None
                return Unknown(self.text(node))
            if kind == 'line':
                if name == 'append_option':
                    args = self.eval_args(node, env)
                    opt = args[0]
                    if isinstance(opt, Obj) and opt.kind == 'option':
                        o = copy.deepcopy(opt)
                        o.attrs['conds'] = self.cond_copy()
                        recv.attrs['options'].append(o)
                    else:
                        self.note('append_option with non-option: %s' % self.text(node)[:120])
                    return None
                if name == 'append_widget':
                    args = self.eval_args(node, env)
                    recv.attrs['widget'] = self.widget_name(args[0])
                    return None
                return Unknown(self.text(node))
            if kind == 'boundmethod':
                return Unknown(self.text(node))
            if kind == 'format' and name == 'str':
                fmt = recv.attrs['fmt']
                for i2, a in enumerate(recv.attrs['args'], 1):
                    fmt = fmt.replace('%%%d%%' % i2, str(a))
                return fmt
            return Unknown(self.text(node))
        if isinstance(recv, ListVal):
            args = self.eval_args(node, env)
            if name in ('push_back', 'emplace_back'):
                recv.items.append(args[0])
                return None
            if name == 'size':
                return len(recv.items)
            if name == 'empty':
                return len(recv.items) == 0
            if name == 'begin':
                return Iter(0)
            if name == 'end':
                return Iter(len(recv.items))
            if name == 'insert' and len(args) == 2 and isinstance(args[0], Iter):
                item = args[1]
                if isinstance(item, Obj) and item.kind == 'page':
                    item.attrs['append_conds'] = self.cond_copy()
                pos = max(0, min(args[0].pos, len(recv.items)))
                recv.items.insert(pos, item)
                return None
            if name in ('erase', 'resize', 'reserve', 'clear', 'pop_back'):
                if recv is self.pages and name == 'erase':
                    self.note('m_pages.erase(...) ignored (pages are only removed at runtime, e.g. when the extruder count shrinks)')
                    return None
                return None
            return Unknown(self.text(node))
        if isinstance(recv, str):
            args = self.eval_args(node, env)
            if name in ('c_str', 'ToStdString', 'ToUTF8', 'utf8_str', 'data'):
                return recv
            if name == 'empty':
                return recv == ''
            if name in ('length', 'size'):
                return len(recv)
            if name == 'find':
                if args and isinstance(args[0], str):
                    return recv.find(args[0])
                return Unknown(self.text(node))
            if name == 'substr':
                if all(isinstance(a, int) for a in args):
                    if len(args) == 1:
                        return recv[args[0]:]
                    return recv[args[0]:args[0] + args[1]]
            return Unknown(self.text(node))
        # receiver unknown: still evaluate arguments for side effects (e.g. lambdas creating pages)
        for a in node.args:
            if a.kind == 'call':
                self.eval(a, env)
        return Unknown(self.text(node))

    # ---------------- entry
    def run_build(self, src, qname, cls, prebound):
        self.cls = cls
        self.cur_parser = src.parser
        self.pages = ListVal([])
        self.symbols = {}
        self.global_env = Env()
        self.global_env.define('m_pages', self.pages)
        self.pinned = set()
        for k, v in prebound.items():
            self.global_env.define(k, v)
            self.pinned.add(k)
        params, body, _ = src.get(qname)
        try:
            self.run_block(body.body, Env(self.global_env))
        except ReturnSig:
            pass
        return self.pages.items


# --------------------------------------------------------------------------------------------
# Serialization
# --------------------------------------------------------------------------------------------


def rel_conds(child, parent):
    n = 0
    while n < len(parent) and n < len(child) and parent[n] == child[n]:
        n += 1
    rest = child[n:]
    rest = [c for c in rest if c != 'true']
    return ' && '.join(paren(c) for c in rest) if rest else None


def ser_option(o, line_conds):
    d = {'key': o.attrs['key'], 'index': o.attrs['index'], 'label': o.attrs['label'], 'sidetext': o.attrs['sidetext']}
    if o.attrs['overrides']:
        d['overrides'] = {k: o.attrs['overrides'][k] for k in sorted(o.attrs['overrides'])}
    if o.attrs.get('synthetic'):
        d['synthetic'] = True
    c = rel_conds(o.attrs.get('conds', []), line_conds)
    if c:
        d['condition'] = c
    return d


def ser_line(ln, group_conds):
    a = ln.attrs
    single = a['single']
    d = {
        'label': None if single else (a['label'] or None),
        'tooltip': None if single else (a['tooltip'] or None),
        'path': a['path'] or None,
        'options': [ser_option(o, a['conds']) for o in a['options']],
        'widget': a['widget'],
    }
    for fk in sorted(a['flags']):
        d[fk] = a['flags'][fk]
    c = rel_conds(a.get('append_conds', a['conds']), group_conds)
    if c:
        d['condition'] = c
    return d


def ser_group(g, page_conds):
    d = {'title': g.attrs['title'] or None, 'icon': g.attrs['icon'] or None}
    c = rel_conds(g.attrs['conds'], page_conds)
    if c:
        d['condition'] = c
    d['lines'] = [ser_line(ln, g.attrs['conds']) for ln in g.attrs['lines']]
    return d


def ser_page(p):
    d = {'title': p.attrs['title'], 'icon': p.attrs['icon'] or None}
    if p.attrs.get('extruder_page'):
        d['extruder_page'] = True
    c = rel_conds(p.attrs.get('append_conds', p.attrs['conds']), [])
    if c:
        d['condition'] = c
    d['groups'] = [ser_group(g, p.attrs['conds']) for g in p.attrs['groups']]
    return d


# --------------------------------------------------------------------------------------------
# PrintConfig helpers (enums, constants, config class members, categories fallback)
# --------------------------------------------------------------------------------------------


def parse_enums(hpp_src):
    enums = {}
    for m in re.finditer(r'\benum\s+(class\s+|struct\s+)?(\w+)\s*(?::\s*[\w\s]+)?\{([^}]*)\}', hpp_src):
        scoped = bool(m.group(1))
        name = m.group(2)
        val = -1
        for item in m.group(3).split(','):
            item = item.strip()
            if not item:
                continue
            mm = re.match(r'(\w+)\s*(?:=\s*(.+))?$', item, re.S)
            if not mm:
                continue
            if mm.group(2) is not None:
                expr = mm.group(2).strip()
                if re.fullmatch(r'-?\d+', expr):
                    val = int(expr)
                elif re.fullmatch(r'0[xX][0-9a-fA-F]+', expr):
                    val = int(expr, 16)
                elif expr in enums:
                    val = enums[expr]
                elif (name + '::' + expr) in enums:
                    val = enums[name + '::' + expr]
                else:
                    val += 1
            else:
                val += 1
            enums[name + '::' + mm.group(1)] = val
            if not scoped:
                enums[mm.group(1)] = val
    return enums


def parse_constants(hpp_src):
    consts = {}
    for m in re.finditer(r'\b(?:inline\s+)?(?:static\s+)?constexpr\s+const\s+char\s*\*\s*(\w+)\s*=\s*"([^"]*)"', hpp_src):
        consts[m.group(1)] = m.group(2)
    return consts


def parse_config_class_members(hpp_src, cls):
    m = re.search(r'PRINT_CONFIG_CLASS_DEFINE\(\s*' + cls + r'\s*,(.*?)\n\)', hpp_src, re.S)
    if not m:
        return []
    return re.findall(r'\(\(\s*[\w:<>\s]+?\s*,\s*(\w+)\s*\)\)', m.group(1))


def parse_categories_fallback(cpp_src):
    """key -> category from `def = this->add("key", ...)` blocks (used when options.json is absent)."""
    cats = {}
    labels = {}
    cur = None
    for m in re.finditer(r'this->add(?:_nullable)?\(\s*"(\w+)"|def->category\s*=\s*L\("([^"]*)"\)'
                         r'|def->(full_label|label)\s*=\s*L\("([^"]*)"\)', cpp_src):
        if m.group(1):
            cur = m.group(1)
            cats.setdefault(cur, '')
            labels.setdefault(cur, {})
        elif m.group(2) is not None and cur:
            cats[cur] = m.group(2)
        elif m.group(3) and cur:
            labels[cur][m.group(3)] = m.group(4)
    return cats, labels


# --------------------------------------------------------------------------------------------
# GUI_Factories
# --------------------------------------------------------------------------------------------


def eval_initializer(src_obj, interp, name_regex):
    """Find `... NAME = { ... };` at namespace level and evaluate the brace initializer."""
    t = src_obj.toks
    p = src_obj.parser
    for i, tk in enumerate(t):
        if tk.kind == 'id' and re.fullmatch(name_regex, tk.val):
            # qualified form SettingsFactory::NAME or plain NAME followed by '=' '{'
            k = i + 1
            if k < len(t) and t[k].kind == 'op' and t[k].val == '=' and t[k + 1].kind == 'op' and t[k + 1].val == '{':
                e = p.match_close(k + 1)
                node = p.parse_expr(k + 1, e + 1)
                interp.cur_parser = p
                return interp.eval(node, Env())
    return None


def to_py(v):
    if isinstance(v, ListVal):
        return [to_py(x) for x in v.items]
    return v


def build_object_settings(factories, interp, options, region_keys, object_keys, cat_of, label_of, notes):
    freq = to_py(eval_initializer(factories, interp, 'FREQ_SETTINGS_BUNDLE_FFF')) or []
    obj_cat = to_py(eval_initializer(factories, interp, 'OBJECT_CATEGORY_SETTINGS')) or []
    part_cat = to_py(eval_initializer(factories, interp, 'PART_CATEGORY_SETTINGS')) or []
    icons_l = to_py(eval_initializer(factories, interp, 'CATEGORY_ICON')) or []
    icons = {k: v for k, v in icons_l}

    # is_improper_category() from GUI_Factories.cpp
    fsrc = factories.src
    m = re.search(r'is_improper_category\s*\([^)]*\)\s*\{(.*?)\n\}', fsrc, re.S)
    single_filament_cats = []
    part_excluded = []
    if m:
        body = m.group(1)
        mm = re.search(r'filaments_cnt\s*==\s*1\s*&&\s*\(([^)]*)\)', body)
        if mm:
            single_filament_cats = re.findall(r'category\s*==\s*"([^"]*)"', mm.group(1))
        mm = re.search(r'!is_object_settings\s*&&\s*category\s*==\s*"([^"]*)"', body)
        if mm:
            part_excluded = [mm.group(1)]
    else:
        notes.append('GUI_Factories: is_improper_category() not found')

    def hierarchy(is_part):
        # SettingsFactory::get_options(): PrintRegionConfig keys (+ PrintObjectConfig keys for objects);
        # StaticPrintConfig::keys() iterates the ConfigDef std::map => alphabetical within each class.
        keys = sorted(region_keys)
        if not is_part:
            keys += sorted(object_keys)
        cats = {}
        for key in keys:
            c = cat_of(key)
            if not c:
                continue
            if is_part and c in part_excluded:
                continue
            cats.setdefault(c, []).append(key)
        out = []
        for c in sorted(cats):  # FullSettingsHierarchy is a std::map
            d = {'name': c, 'icon': icons.get(c), 'keys': cats[c],
                 'labels': [label_of(k) for k in cats[c]]}
            if c in single_filament_cats:
                d['condition'] = 'filaments_cnt != 1'
            out.append(d)
        return out

    def table(is_part):
        # SettingsFactory::get_visible_options(): PART map (+ OBJECT map for objects) sorted by priority
        part = {c: list(v) for c, v in part_cat}
        objm = {c: list(v) for c, v in obj_cat}
        names = sorted(set(part) | (set() if is_part else set(objm)))
        out = []
        for c in names:
            items = list(part.get(c, []))
            if not is_part:
                items += objm.get(c, [])
            items = sorted(items, key=lambda x: x[2])
            out.append({'name': c, 'icon': icons.get(c), 'keys': [x[0] for x in items],
                        'priorities': [x[2] for x in items]})
        return out

    frequent = []
    for c, keys in sorted(freq, key=lambda x: x[0]):  # SettingsFactory::Bundle is a std::map
        frequent.append({'name': c, 'icon': icons.get(c), 'keys': keys})

    return {
        'source': 'GUI_Factories.cpp get_full_settings_hierarchy(): option.category of PrintRegionConfig '
                  '(+ PrintObjectConfig for objects) keys, categories sorted by name, empty categories '
                  'skipped, %s hidden when only one filament, %s hidden for parts' % (
                      '/'.join(single_filament_cats), '/'.join(part_excluded)),
        'categories': hierarchy(False),
        'part_settings': {'categories': hierarchy(True)},
        'frequent': {'note': 'FREQ_SETTINGS_BUNDLE_FFF; its popup menu is disabled in Bambu Studio '
                             '(create_freq_settings_popupmenu call commented out). For parts "layer_height" '
                             'is dropped from "Quality".',
                     'categories': frequent},
        'table_settings': {'note': 'OBJECT_/PART_CATEGORY_SETTINGS used by the object table '
                                   '(get_visible_options: part entries + object entries, sorted by priority)',
                           'object': table(False), 'part': table(True)},
        'category_icons': {k: icons[k] for k in sorted(icons)},
    }


# --------------------------------------------------------------------------------------------
# main
# --------------------------------------------------------------------------------------------


def collect_keys(node, acc):
    if isinstance(node, dict):
        if 'key' in node and 'index' in node and not node.get('synthetic'):
            acc.add(node['key'])
        for k, v in node.items():
            if k == 'keys' and isinstance(v, list):
                acc.update(x for x in v if isinstance(x, str))
            else:
                collect_keys(v, acc)
    elif isinstance(node, list):
        for x in node:
            collect_keys(x, acc)


def collect_condition_names(node, acc):
    if isinstance(node, dict):
        for k, v in node.items():
            if k == 'condition' and isinstance(v, str):
                acc.update(re.findall(r'[A-Za-z_]\w*', v))
            else:
                collect_condition_names(v, acc)
    elif isinstance(node, list):
        for x in node:
            collect_condition_names(x, acc)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('--src', required=True, help='path to the BambuStudio source checkout')
    ap.add_argument('--options', help='options.json produced by gen_options.py (for validation/labels)')
    ap.add_argument('--out', required=True)
    args = ap.parse_args()

    gui = os.path.join(args.src, 'src', 'slic3r', 'GUI')
    lib = os.path.join(args.src, 'src', 'libslic3r')
    tab = Source(os.path.join(gui, 'Tab.cpp'))
    pcfg = Source(os.path.join(lib, 'PrintConfig.cpp'))
    factories = Source(os.path.join(gui, 'GUI_Factories.cpp'))
    with open(os.path.join(lib, 'PrintConfig.hpp'), encoding='utf-8') as f:
        hpp = preprocess(f.read())

    options = None
    if args.options and os.path.exists(args.options):
        with open(args.options, encoding='utf-8') as f:
            oj = json.load(f)
        options = oj.get('options', {})
    notes = []

    enums = parse_enums(hpp)
    constants = parse_constants(hpp)
    interp = Interp([tab, pcfg], options, enums, constants, notes)

    tabs = {}
    symbols_out = {}
    builds = [
        ('process', 'TabPrint::build', 'TabPrint', {'m_type': EnumConst('Preset::TYPE_PRINT')}),
        ('filament', 'TabFilament::build', 'TabFilament', {'m_type': EnumConst('Preset::TYPE_FILAMENT')}),
        # TabPrinter::build() calls build_fff() for FFF printers; single extruder, initial build.
        ('printer', 'TabPrinter::build_fff', 'TabPrinter', {
            'm_type': EnumConst('Preset::TYPE_PRINTER'),
            'm_printer_technology': EnumConst('ptFFF'),
            'ptFFF': EnumConst('ptFFF'), 'ptSLA': EnumConst('ptSLA'),
            'm_extruders_count': 1, 'm_extruders_count_old': 0, 'm_rebuild_kinematics_page': False}),
    ]
    for tab_name, qn, cls, pre in builds:
        pages = interp.run_build(tab, qn, cls, pre)
        tabs[tab_name] = [ser_page(p) for p in pages]
        names = set()
        collect_condition_names(tabs[tab_name], names)
        todo = list(names)
        while todo:
            n = todo.pop()
            if n in interp.symbols:
                for m2 in re.findall(r'[A-Za-z_]\w*', interp.symbols[n]):
                    if m2 not in names:
                        names.add(m2)
                        todo.append(m2)
        syms = {n: interp.symbols[n] for n in sorted(names) if n in interp.symbols}
        if syms:
            symbols_out[tab_name] = syms

    # object settings
    if options is not None:
        region_keys = oj.get('region_config_keys') or parse_config_class_members(hpp, 'PrintRegionConfig')
        object_keys = oj.get('object_config_keys') or parse_config_class_members(hpp, 'PrintObjectConfig')

        def cat_of(k):
            o = options.get(k)
            return (o or {}).get('category') or ''

        def label_of(k):
            o = options.get(k) or {}
            return o.get('full_label') or o.get('label')
    else:
        notes.append('options.json not given: categories/labels parsed directly from PrintConfig.cpp')
        region_keys = parse_config_class_members(hpp, 'PrintRegionConfig')
        object_keys = parse_config_class_members(hpp, 'PrintObjectConfig')
        cats, labels = parse_categories_fallback(pcfg.src)

        def cat_of(k):
            return cats.get(k, '')

        def label_of(k):
            lb = labels.get(k, {})
            return lb.get('full_label') or lb.get('label')

    obj_settings = build_object_settings(factories, interp, options, region_keys, object_keys, cat_of, label_of,
                                         notes)

    out = {'source_version': SOURCE_VERSION, 'tabs': tabs}
    if symbols_out:
        out['condition_symbols'] = symbols_out
    out['object_settings'] = obj_settings
    if options is not None:
        used = set()
        collect_keys(tabs, used)
        collect_keys(obj_settings, used)
        out['unknown_keys'] = sorted(k for k in used if k not in options)
    else:
        out['unknown_keys'] = None
    out['unparsed'] = notes

    os.makedirs(os.path.dirname(os.path.abspath(args.out)), exist_ok=True)
    with open(args.out, 'w', encoding='utf-8') as f:
        json.dump(out, f, indent=1, ensure_ascii=False)
        f.write('\n')

    summary = ', '.join('%s: %d pages' % (k, len(v)) for k, v in tabs.items())
    print('wrote %s (%s; %d unknown keys; %d notes)' % (
        args.out, summary, len(out['unknown_keys'] or []), len(notes)), file=sys.stderr)


if __name__ == '__main__':
    main()
