"""Tiny C++-subset front end shared by the bambu-slicer generator scripts.

Stdlib only. Provides:
  * preprocess(text, defined)  - strips comments, evaluates #if/#ifdef/#else/#endif,
                                 drops other directives; keeps line structure.
  * tokenize(text)             - C++ tokens with line numbers.
  * Parser                     - statement / expression parser for the very small
                                 subset of C++ used by option-definition code.
  * find_function_body(...)    - locate `Class::method(...) { ... }` bodies.
"""

import re

# ----------------------------------------------------------------------------
# Preprocessing
# ----------------------------------------------------------------------------


def strip_comments(text):
    """Remove // and /* */ comments, string/char literal aware.
    Newlines inside block comments are preserved so line numbers stay valid."""
    out = []
    i, n = 0, len(text)
    while i < n:
        c = text[i]
        if c == '/' and i + 1 < n and text[i + 1] == '/':
            j = text.find('\n', i)
            if j < 0:
                j = n
            # a line comment ending in backslash continues; ignore that subtlety
            i = j
            continue
        if c == '/' and i + 1 < n and text[i + 1] == '*':
            j = text.find('*/', i + 2)
            if j < 0:
                j = n - 2
            out.append('\n' * text.count('\n', i, j + 2))
            out.append(' ')
            i = j + 2
            continue
        if c == '"' or c == "'":
            j = i + 1
            while j < n and text[j] != c:
                if text[j] == '\\':
                    j += 1
                elif text[j] == '\n':
                    break
                j += 1
            out.append(text[i:j + 1])
            i = j + 1
            continue
        out.append(c)
        i += 1
    return ''.join(out)


def _eval_pp_condition(expr, defined):
    expr = expr.strip()
    expr = re.sub(r'defined\s*\(\s*(\w+)\s*\)', lambda m: '1' if m.group(1) in defined else '0', expr)
    expr = re.sub(r'defined\s+(\w+)', lambda m: '1' if m.group(1) in defined else '0', expr)
    expr = expr.replace('&&', ' and ').replace('||', ' or ')
    expr = re.sub(r'!(?!=)', ' not ', expr)

    def ident(m):
        w = m.group(0)
        if w in ('and', 'or', 'not'):
            return w
        if w in defined:
            v = defined[w]
            return str(v if v is not None else 1)
        return '0'
    expr = re.sub(r'[A-Za-z_]\w*', ident, expr)
    try:
        return bool(eval(expr, {'__builtins__': {}}, {}))
    except Exception:
        return False


def preprocess(text, defined=None, notes=None):
    """Comment stripping + conditional compilation. Lines inside inactive
    branches are blanked (kept as empty lines to preserve numbering)."""
    if defined is None:
        defined = {}
    text = strip_comments(text)
    # join backslash continuations of directives (keep the line count)
    lines = text.split('\n')
    out = []
    stack = []  # entries: [parent_active, this_branch_active, any_taken]
    active = True
    i = 0
    while i < len(lines):
        line = lines[i]
        stripped = line.strip()
        if stripped.startswith('#'):
            full = stripped
            extra = 0
            while full.endswith('\\') and i + 1 + extra < len(lines):
                extra += 1
                full = full[:-1] + ' ' + lines[i + extra].strip()
            d = re.match(r'#\s*(\w+)\s*(.*)', full)
            kw = d.group(1) if d else ''
            arg = d.group(2) if d else ''
            if kw in ('if', 'ifdef', 'ifndef'):
                if kw == 'if':
                    cond = _eval_pp_condition(arg, defined)
                elif kw == 'ifdef':
                    cond = arg.split()[0] in defined
                else:
                    cond = arg.split()[0] not in defined
                stack.append([active, cond, cond])
                active = active and cond
            elif kw == 'elif':
                parent, _, taken = stack[-1]
                cond = (not taken) and _eval_pp_condition(arg, defined)
                stack[-1][1] = cond
                stack[-1][2] = taken or cond
                active = parent and cond
            elif kw == 'else':
                parent, _, taken = stack[-1]
                stack[-1][1] = not taken
                stack[-1][2] = True
                active = parent and not taken
            elif kw == 'endif':
                parent, _, _ = stack.pop()
                active = parent
            elif kw == 'define' and active:
                m = re.match(r'(\w+)(?:\s+(.*))?$', arg)
                if m and '(' not in m.group(1):
                    defined.setdefault(m.group(1), None)
            out.extend([''] * (1 + extra))
            i += 1 + extra
            continue
        out.append(line if active else '')
        i += 1
    return '\n'.join(out)


# ----------------------------------------------------------------------------
# Tokenizer
# ----------------------------------------------------------------------------

class Tok:
    __slots__ = ('kind', 'val', 'line')

    def __init__(self, kind, val, line):
        self.kind = kind  # 'id', 'num', 'str', 'chr', 'op'
        self.val = val
        self.line = line

    def __repr__(self):
        return '%s:%r@%d' % (self.kind, self.val, self.line)


_OPS3 = ('<<=', '>>=', '...', '->*')
_OPS2 = ('::', '->', '==', '!=', '<=', '>=', '&&', '||', '++', '--', '+=', '-=', '*=', '/=', '%=',
         '&=', '|=', '^=', '<<')
_ESC = {'n': '\n', 't': '\t', 'r': '\r', '0': '\0', '\\': '\\', '"': '"', "'": "'", 'a': '\a',
        'b': '\b', 'f': '\f', 'v': '\v', '?': '?'}

_num_re = re.compile(r'(0[xX][0-9a-fA-F]+|(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?)([uUlLfF]*)')


def unescape_c(s):
    out = []
    i = 0
    while i < len(s):
        c = s[i]
        if c == '\\' and i + 1 < len(s):
            e = s[i + 1]
            if e == 'x':
                m = re.match(r'[0-9a-fA-F]+', s[i + 2:])
                out.append(chr(int(m.group(0), 16)))
                i += 2 + len(m.group(0))
                continue
            if e in '01234567' and e != '0' or (e == '0' and i + 2 < len(s) and s[i + 2] in '01234567'):
                m = re.match(r'[0-7]{1,3}', s[i + 1:])
                out.append(chr(int(m.group(0), 8)))
                i += 1 + len(m.group(0))
                continue
            out.append(_ESC.get(e, e))
            i += 2
            continue
        out.append(c)
        i += 1
    return ''.join(out)


def tokenize(text):
    toks = []
    i, n, line = 0, len(text), 1
    while i < n:
        c = text[i]
        if c == '\n':
            line += 1
            i += 1
            continue
        if c.isspace():
            i += 1
            continue
        # string literal with optional prefix
        m = re.match(r'(u8|u|U|L)?"', text[i:i + 3])
        if m and (m.group(1) is None or not (i > 0 and (text[i - 1].isalnum() or text[i - 1] == '_'))):
            j = i + len(m.group(0))
            buf = []
            while j < n and text[j] != '"':
                if text[j] == '\\':
                    buf.append(text[j:j + 2])
                    j += 2
                    continue
                buf.append(text[j])
                j += 1
            raw = ''.join(buf)
            toks.append(Tok('str', unescape_c(raw), line))
            line += raw.count('\n')
            i = j + 1
            continue
        if c == "'":
            j = i + 1
            buf = []
            while j < n and text[j] != "'":
                if text[j] == '\\':
                    buf.append(text[j:j + 2])
                    j += 2
                    continue
                buf.append(text[j])
                j += 1
            toks.append(Tok('chr', unescape_c(''.join(buf)), line))
            i = j + 1
            continue
        if c.isalpha() or c == '_':
            j = i + 1
            while j < n and (text[j].isalnum() or text[j] == '_'):
                j += 1
            toks.append(Tok('id', text[i:j], line))
            i = j
            continue
        if c.isdigit() or (c == '.' and i + 1 < n and text[i + 1].isdigit()):
            m = _num_re.match(text, i)
            lit, suf = m.group(1), m.group(2)
            if lit.lower().startswith('0x'):
                v = int(lit, 16)
            elif ('.' in lit or 'e' in lit.lower() or 'f' in suf.lower()):
                v = float(lit)
            else:
                v = int(lit)
            toks.append(Tok('num', v, line))
            i = m.end()
            continue
        if text[i:i + 3] in _OPS3:
            toks.append(Tok('op', text[i:i + 3], line))
            i += 3
            continue
        if text[i:i + 2] in _OPS2:
            toks.append(Tok('op', text[i:i + 2], line))
            i += 2
            continue
        toks.append(Tok('op', c, line))
        i += 1
    return toks


# ----------------------------------------------------------------------------
# AST
# ----------------------------------------------------------------------------

class Node:
    def __init__(self, kind, **kw):
        self.kind = kind
        self.__dict__.update(kw)

    def __repr__(self):
        d = dict(self.__dict__)
        d.pop('kind')
        return 'Node(%s %r)' % (self.kind, d)


# identifiers after which '<' opens a template argument list
TEMPLATE_NAMES = {
    'ConfigOptionEnum', 'ConfigOptionEnumsGenericTempl', 'ConfigOptionVector', 'ConfigOptionSingle',
    'static_cast', 'dynamic_cast', 'const_cast', 'reinterpret_cast', 'to_upper_copy',
    'to_lower_copy', 'vector', 'map', 'set', 'unordered_map', 'unordered_set', 'pair', 'array',
    'unique_ptr', 'shared_ptr', 'numeric_limits', 'optional', 'function', 'lexical_cast',
    'initializer_list', 'get_default_value', 'tuple', 'basic_string',
}

TYPE_KEYWORDS = {'int', 'double', 'float', 'bool', 'char', 'void', 'unsigned', 'size_t', 'long',
                 'short', 'auto', 'signed'}
QUALIFIERS = {'const', 'static', 'constexpr', 'inline', 'volatile', 'mutable', 'extern',
              'struct', 'typename'}


class ParseError(Exception):
    pass


class Parser:
    def __init__(self, toks):
        self.t = toks
        self.i = 0

    # -- helpers --
    def peek(self, k=0):
        j = self.i + k
        return self.t[j] if j < len(self.t) else Tok('eof', None, self.t[-1].line if self.t else 0)

    def at(self, val, k=0):
        tk = self.peek(k)
        return tk.kind in ('op', 'id') and tk.val == val

    def next(self):
        tk = self.peek()
        self.i += 1
        return tk

    def expect(self, val):
        tk = self.next()
        if tk.val != val:
            raise ParseError('expected %r got %r at line %d' % (val, tk.val, tk.line))
        return tk

    def skip_balanced(self):
        """Skip a balanced (...)/{...}/[...] group starting at current token; return tokens inside."""
        open_ = self.next().val
        close = {'(': ')', '{': '}', '[': ']', '<': '>'}[open_]
        depth = 1
        start = self.i
        while depth:
            tk = self.next()
            if tk.kind == 'eof':
                raise ParseError('unbalanced')
            if tk.kind == 'op':
                if tk.val == open_:
                    depth += 1
                elif tk.val == close:
                    depth -= 1
        return self.t[start:self.i - 1]

    # -- statements --
    def parse_statements(self, until='}'):
        stmts = []
        while True:
            tk = self.peek()
            if tk.kind == 'eof' or (until and tk.kind == 'op' and tk.val == until):
                break
            stmts.append(self.parse_statement())
        return stmts

    def parse_statement(self):
        tk = self.peek()
        line = tk.line
        if tk.kind == 'op' and tk.val == ';':
            self.next()
            return Node('empty', line=line)
        if tk.kind == 'op' and tk.val == '{':
            self.next()
            body = self.parse_statements('}')
            self.expect('}')
            return Node('block', body=body, line=line)
        if tk.kind == 'id':
            v = tk.val
            if v == 'if':
                self.next()
                self.expect('(')
                start = self.i - 1
                cond = self.parse_expr()
                self.expect(')')
                cond_text = toks_text(self.t[start + 1:self.i - 1])
                then = self.parse_statement()
                other = None
                if self.at('else'):
                    self.next()
                    other = self.parse_statement()
                return Node('if', cond=cond, cond_text=cond_text, then=then, other=other, line=line)
            if v in ('for', 'while'):
                self.next()
                self.expect('(')
                if v == 'for':
                    hdr_start = self.i
                    # find ':' at depth 0 before ')' for range-for
                    depth, j, colon = 0, self.i, None
                    while True:
                        t2 = self.t[j]
                        if t2.kind == 'op' and t2.val in '([{':
                            depth += 1
                        elif t2.kind == 'op' and t2.val in ')]}':
                            if depth == 0:
                                break
                            depth -= 1
                        elif t2.kind == 'op' and t2.val == ':' and depth == 0:
                            colon = j
                        j += 1
                    if colon is not None:
                        decl_toks = self.t[hdr_start:colon]
                        var = [x for x in decl_toks if x.kind == 'id'][-1].val
                        self.i = colon + 1
                        rng = self.parse_expr()
                        self.expect(')')
                        body = self.parse_statement()
                        return Node('rangefor', var=var, rng=rng, body=body, line=line)
                    self.i = hdr_start - 1
                    hdr = self.skip_balanced()
                    body = self.parse_statement()
                    return Node('unsupported', what='for(%s)' % toks_text(hdr), line=line)
                self.i -= 1
                hdr = self.skip_balanced()
                body = self.parse_statement()
                return Node('unsupported', what='while(%s)' % toks_text(hdr), line=line)
            if v == 'switch':
                self.next()
                self.expect('(')
                expr = self.parse_expr()
                self.expect(')')
                self.expect('{')
                body = self.parse_statements('}')
                self.expect('}')
                return Node('switch', expr=expr, body=body, line=line)
            if v == 'case':
                self.next()
                e = self.parse_expr()
                self.expect(':')
                return Node('case', expr=e, line=line)
            if v == 'default' and self.at(':', 1):
                self.next()
                self.next()
                return Node('case', expr=None, line=line)
            if v in ('break', 'continue'):
                self.next()
                self.expect(';')
                return Node(v, line=line)
            if v == 'return':
                self.next()
                e = None if self.at(';') else self.parse_expr()
                self.expect(';')
                return Node('return', expr=e, line=line)
            if v == 'struct' and self.peek(1).kind == 'id' and self.at('{', 2):
                self.next()
                name = self.next().val
                inner = self.skip_balanced()
                fields = []
                # fields: "... name ;"
                cur = []
                for x in inner:
                    if x.kind == 'op' and x.val == ';':
                        ids = [y for y in cur if y.kind == 'id']
                        if ids:
                            fields.append(ids[-1].val)
                        cur = []
                    else:
                        cur.append(x)
                self.expect(';')
                return Node('struct', name=name, fields=fields, line=line)
        # declaration?
        decl = self.try_parse_decl()
        if decl is not None:
            return decl
        start = self.i
        e = self.parse_expr()
        if not self.at(';'):
            raise ParseError('expected ; at line %d (got %r)' % (self.peek().line, self.peek().val))
        self.next()
        return Node('expr', expr=e, line=line, text=toks_text(self.t[start:self.i - 1]))

    def parse_type(self):
        """Parse a type name; returns its text or None (position restored on failure)."""
        save = self.i
        parts = []
        while self.peek().kind == 'id' and self.peek().val in QUALIFIERS:
            self.next()
        tk = self.peek()
        if tk.kind != 'id':
            self.i = save
            return None
        if self.at('::'):
            self.next()
        name = self.parse_path_text()
        if name is None:
            self.i = save
            return None
        parts.append(name)
        while self.peek().kind == 'id' and self.peek().val in TYPE_KEYWORDS | {'const'}:
            parts.append(self.next().val)
        while self.peek().kind == 'op' and self.peek().val in ('*', '&', '&&'):
            parts.append(self.next().val)
            while self.at('const'):
                self.next()
        return ' '.join(parts)

    def parse_path_text(self):
        """ident(::ident)* with optional template args; returns text."""
        tk = self.peek()
        if tk.kind != 'id':
            return None
        self.next()
        text = tk.val
        while True:
            if self.at('<') and text.split('::')[-1] in TEMPLATE_NAMES:
                inner = self.skip_balanced_angle()
                text += '<' + toks_text(inner) + '>'
                continue
            if self.at('::') and self.peek(1).kind == 'id':
                self.next()
                text += '::' + self.next().val
                continue
            break
        return text

    def skip_balanced_angle(self):
        self.expect('<')
        depth = 1
        start = self.i
        while depth:
            tk = self.next()
            if tk.kind == 'eof':
                raise ParseError('unbalanced <')
            if tk.kind == 'op':
                if tk.val == '<':
                    depth += 1
                elif tk.val == '>':
                    depth -= 1
                elif tk.val == '>>':
                    depth -= 2
        return self.t[start:self.i - 1]

    def try_parse_decl(self):
        save = self.i
        line = self.peek().line
        first = self.peek()
        if first.kind != 'id':
            return None
        ty = self.parse_type()
        if ty is None:
            self.i = save
            return None
        tk = self.peek()
        if tk.kind == 'id' and tk.val not in QUALIFIERS and self.peek(1).kind == 'op' and \
                self.peek(1).val in ('=', '{', ';', '(', '[', ','):
            name = self.next().val
            init = None
            if self.at('='):
                self.next()
                init = self.parse_expr()
            elif self.at('{'):
                init = self.parse_primary()  # brace list
            elif self.at('('):
                self.next()
                args = self.parse_args(')')
                init = Node('ctor', type=ty, args=args, brace=False)
            if not self.at(';'):
                raise ParseError('decl: expected ; at line %d' % self.peek().line)
            self.next()
            return Node('decl', type=ty, name=name, init=init, line=line)
        self.i = save
        return None

    # -- expressions --
    PREC = [
        ('=', '+=', '-=', '*=', '/=', '|=', '&='),
        ('?',),
        ('||',),
        ('&&',),
        ('|',),
        ('^',),
        ('&',),
        ('==', '!='),
        ('<', '>', '<=', '>='),
        ('<<',),
        ('+', '-'),
        ('*', '/', '%'),
    ]

    def parse_expr(self, level=0):
        if level == len(self.PREC):
            return self.parse_unary()
        ops = self.PREC[level]
        if level == 0:
            lhs = self.parse_expr(1)
            if self.peek().kind == 'op' and self.peek().val in ops:
                op = self.next().val
                rhs = self.parse_expr(0)  # right assoc
                return Node('assign', op=op, target=lhs, value=rhs)
            return lhs
        if ops == ('?',):
            c = self.parse_expr(level + 1)
            if self.at('?'):
                self.next()
                a = self.parse_expr(0)
                self.expect(':')
                b = self.parse_expr(level)
                return Node('cond', c=c, a=a, b=b)
            return c
        lhs = self.parse_expr(level + 1)
        while self.peek().kind == 'op' and self.peek().val in ops:
            op = self.next().val
            rhs = self.parse_expr(level + 1)
            lhs = Node('bin', op=op, a=lhs, b=rhs)
        return lhs

    def parse_unary(self):
        tk = self.peek()
        if tk.kind == 'op' and tk.val in ('-', '+', '!', '&', '*', '~'):
            self.next()
            return Node('un', op=tk.val, a=self.parse_unary())
        if tk.kind == 'op' and tk.val == '(':
            # C-style cast?
            j = self.i + 1
            k = j
            while self.t[k].kind == 'id' and (self.t[k].val in TYPE_KEYWORDS or self.t[k].val in QUALIFIERS):
                k += 1
            if k > j and self.t[k].kind == 'op' and self.t[k].val in (')', '*'):
                while self.t[k].val == '*':
                    k += 1
                if self.t[k].val == ')':
                    ty = toks_text(self.t[j:k])
                    self.i = k + 1
                    return Node('cast', type=ty, a=self.parse_unary())
        if tk.kind == 'id' and tk.val == 'new':
            self.next()
            ty = self.parse_path_text()
            if self.at('('):
                self.next()
                args = self.parse_args(')')
                node = Node('ctor', type=ty, args=args, brace=False)
            elif self.at('{'):
                self.next()
                args = self.parse_args('}')
                node = Node('ctor', type=ty, args=args, brace=True)
            else:
                node = Node('ctor', type=ty, args=[], brace=False)
            return self.parse_postfix(node)
        return self.parse_postfix(self.parse_primary())

    def parse_args(self, close):
        args = []
        while not self.at(close):
            args.append(self.parse_expr(1))
            if self.at(','):
                self.next()
        self.expect(close)
        return args

    def parse_primary(self):
        tk = self.peek()
        if tk.kind == 'str':
            s = []
            while self.peek().kind == 'str':
                s.append(self.next().val)
            return Node('lit', v=''.join(s))
        if tk.kind in ('num', 'chr'):
            self.next()
            return Node('lit', v=tk.val)
        if tk.kind == 'op' and tk.val == '(':
            self.next()
            e = self.parse_expr()
            self.expect(')')
            return e
        if tk.kind == 'op' and tk.val == '{':
            self.next()
            items = self.parse_args('}')
            return Node('list', items=items)
        if tk.kind == 'op' and tk.val == '::':
            self.next()
            return self.parse_primary()
        if tk.kind == 'id':
            name = self.parse_path_text()
            if name in ('true', 'false'):
                return Node('lit', v=(name == 'true'))
            if name in ('nullptr', 'NULL'):
                return Node('lit', v=None)
            if name in ('static_cast', 'dynamic_cast', 'const_cast', 'reinterpret_cast') or \
                    re.match(r'(static|dynamic|const|reinterpret)_cast<', name):
                self.expect('(')
                e = self.parse_expr()
                self.expect(')')
                return e
            if self.at('{') and (name[:1].isupper() or '::' in name or '<' in name):
                # Type{...} construction
                self.next()
                args = self.parse_args('}')
                return Node('ctor', type=name, args=args, brace=True)
            return Node('name', name=name)
        raise ParseError('unexpected token %r at line %d' % (tk.val, tk.line))

    def parse_postfix(self, node):
        while True:
            if self.at('('):
                self.next()
                args = self.parse_args(')')
                node = Node('call', fn=node, args=args)
            elif self.at('.') or self.at('->'):
                self.next()
                name = self.next().val
                if self.at('<') and name in TEMPLATE_NAMES:
                    self.skip_balanced_angle()
                node = Node('member', obj=node, name=name)
            elif self.at('['):
                self.next()
                idx = self.parse_expr()
                self.expect(']')
                node = Node('index', obj=node, idx=idx)
            elif self.at('++') or self.at('--'):
                self.next()
            else:
                return node


def toks_text(toks):
    out = []
    prev = None
    for t in toks:
        if t.kind == 'str':
            s = '"' + t.val.replace('\\', '\\\\').replace('"', '\\"').replace('\n', '\\n') + '"'
        elif t.kind == 'chr':
            s = "'" + t.val + "'"
        else:
            s = str(t.val)
        if prev is not None:
            glue = (prev.kind == 'op' and prev.val in ('(', '[', '::', '->', '.', '!', '<')) or \
                   (t.kind == 'op' and t.val in (')', ']', ',', ';', '::', '->', '.', '(', '[', '>'))
            if not glue:
                out.append(' ')
        out.append(s)
        prev = t
    return ''.join(out)


def find_function_body(toks, qualified_name, start=0):
    """Return (begin, end) token index range of the body of a function whose
    qualified name (e.g. 'PrintConfigDef::init_fff_params') appears in a definition."""
    parts = qualified_name.split('::')
    n = len(parts)
    i = start
    while i < len(toks):
        ok = True
        for k, p in enumerate(parts):
            j = i + 2 * k
            if j >= len(toks) or toks[j].val != p or (k < n - 1 and (j + 1 >= len(toks) or toks[j + 1].val != '::')):
                ok = False
                break
        if ok:
            j = i + 2 * (n - 1) + 1
            if j < len(toks) and toks[j].val == '(':
                # skip params
                depth = 0
                while True:
                    if toks[j].val == '(':
                        depth += 1
                    elif toks[j].val == ')':
                        depth -= 1
                        if depth == 0:
                            break
                    j += 1
                j += 1
                while j < len(toks) and toks[j].val not in ('{', ';'):
                    j += 1
                if j < len(toks) and toks[j].val == '{':
                    depth = 0
                    b = j
                    while True:
                        if toks[j].kind == 'op' and toks[j].val == '{':
                            depth += 1
                        elif toks[j].kind == 'op' and toks[j].val == '}':
                            depth -= 1
                            if depth == 0:
                                return b + 1, j
                        j += 1
        i += 1
    return None
