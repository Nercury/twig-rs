"""Turns the state machine that re2rust writes as code into tables.

    python -I tools/timelib/scanner_tables.py <re2rust output> <scanner.rs>

re2rust has one code model for Rust: a loop around a `match` with one arm for each state. The scanner of
parse_date.re has 1,376 of them in one function of 53,000 lines, on which LLVM spends 40 seconds of every optimised
build. Nearly all of these arms only look at the next byte to choose the next state, so this script evaluates them for
every byte and writes the results as tables: a small loop runs the automaton, and the `match` keeps the arms that hold
an action, whose code is copied as it is. The optimised build of the scanner takes 2 seconds, and its 68 KB of tables
replace 215 KB of machine code.

The conversion is mechanical and stops at anything it does not know. Before writing, it compares for every state and
every byte what the tables say with what the arms say.
"""

import re
import sys

START = "match yystate {"
END = '_ => panic!("internal lexer error"),'
ACCEPT = r"yyaccept = (\d+);"
BACKUP = r"marker = cursor;"
SKIP = r"cursor = cursor\.wrapping_add\(1\);"
FILL = r"if s\.lim\.wrapping_sub\(cursor\) < (\d+) \{\s*return EOI;\s*\}"
PEEK = r"yych = s\.str\[cursor\];"
RESTORE = r"cursor = marker;"
GOTO = r"yystate = (\d+);\s*continue 'yyl;"
# where a state begins that reads a byte: in the indentation of an arm's own statements
READ = re.compile(
    r"(?m)^(?: {16}yyaccept = .*\n {16}marker = .*\n)?(?: {16}if s\.lim.*\n.*\n {16}\}\n)?"
    r" {16}yych = s\.str.*\n"
)
TOKEN = re.compile(r"\s*(0x[0-9A-F]+|\d+|\.\.=|<=|>=|==|!=|=>|[a-z_][A-Za-z_]*|\S)")


class Unknown(Exception):
    """Code that is not one of the forms re2rust writes for a transition."""


class Tree:
    """The decision of a transition: nested tests of one variable that end in "go to state N"."""

    def __init__(self, text, variable, bitmap):
        self.tokens = TOKEN.findall(text)
        self.at = 0
        self.variable = variable
        self.bitmap = bitmap
        self.root = self.block()
        if self.tokens[self.at :] not in ([], ["}"]):
            raise Unknown(self.tokens[self.at : self.at + 8])

    def peek(self):
        return self.tokens[self.at] if self.at < len(self.tokens) else None

    def take(self, *expected):
        for token in expected:
            if self.peek() != token:
                raise Unknown((token, self.tokens[self.at : self.at + 8]))
            self.at += 1

    def number(self):
        token = self.peek()
        if token is None or not re.fullmatch(r"0x[0-9A-F]+|\d+", token):
            raise Unknown(token)
        self.at += 1
        return int(token, 0)

    def block(self):
        """Statements up to the `}` that ends the block, or the end."""
        statements = []
        while self.peek() not in (None, "}"):
            statements.append(self.statement())
        return statements

    def statement(self):
        if self.peek() == "cursor":
            self.take("cursor", "=", "cursor", ".", "wrapping_add", "(", "1", ")", ";")
            return ("skip",)
        if self.peek() == "yystate":
            self.take("yystate", "=")
            target = self.number()
            self.take(";", "continue", "'", "yyl", ";")
            return ("goto", target)
        if self.peek() == "match":
            self.take("match", self.variable, "{")
            arms = []
            while self.peek() != "}":
                if self.peek() == "_":
                    self.take("_")
                    ranges = [(0, 255)]
                else:
                    ranges = [self.range()]
                    while self.peek() == "|":
                        self.take("|")
                        ranges.append(self.range())
                self.take("=>", "{")
                arms.append((ranges, self.block()))
                self.take("}")
                if self.peek() == ",":
                    self.take(",")
            self.take("}")
            return ("match", arms)
        self.take("if")
        test = self.test()
        self.take("{")
        then = self.block()
        self.take("}")
        otherwise = []
        if self.peek() == "else":
            self.take("else", "{")
            otherwise = self.block()
            self.take("}")
        return ("if", test, then, otherwise)

    def range(self):
        first = self.number()
        if self.peek() == "..=":
            self.take("..=")
            return (first, self.number())
        return (first, first)

    def test(self):
        if self.peek() == "(":
            self.take("(", "yybm", "[")
            offset = self.number()
            self.take("+", self.variable, "as", "usize", "]", "&")
            mask = self.number()
            self.take(")", "!=", "0")
            return lambda v: self.bitmap[offset + v] & mask != 0
        self.take(self.variable)
        operator = self.peek()
        self.take(operator)
        n = self.number()
        tests = {
            "<=": lambda v: v <= n,
            ">=": lambda v: v >= n,
            "==": lambda v: v == n,
            "!=": lambda v: v != n,
        }
        if operator not in tests:
            raise Unknown(operator)
        return tests[operator]

    def decide(self, value):
        """The state `value` leads to, and how often the cursor moves on the way."""
        skips = 0

        def run(statements):
            nonlocal skips
            for statement in statements:
                if statement[0] == "skip":
                    skips += 1
                elif statement[0] == "goto":
                    return statement[1]
                elif statement[0] == "if":
                    target = run(statement[2] if statement[1](value) else statement[3])
                    if target is not None:
                        return target
                else:
                    for ranges, arm in statement[1]:
                        if any(first <= value <= last for first, last in ranges):
                            target = run(arm)
                            if target is not None:
                                return target
                            break
            return None

        target = run(self.root)
        return target, skips


class State:
    """One state: an action, or a transition with what it does before it decides."""

    def __init__(self, text, bitmap, after):
        self.accept = None
        self.restore = self.reads = False
        self.need = 0
        self.after = after
        rest = text.strip()

        def prefix(pattern):
            nonlocal rest
            m = re.match(pattern, rest)
            if m:
                rest = rest[m.end() :].lstrip()
            return m

        m = prefix(ACCEPT)
        if m:
            self.accept = int(m.group(1))
            if not prefix(BACKUP):
                raise Unknown(rest[:40])
        if prefix(RESTORE):
            self.restore = True
        m = prefix(FILL)
        if m:
            self.need = int(m.group(1))
        if prefix(PEEK):
            self.reads = True
        elif self.need or self.accept is not None:
            raise Unknown(rest[:40])
        self.tree = Tree(rest, "yyaccept" if self.restore else "yych", bitmap)

    def decide(self, value):
        target, skips = self.tree.decide(value)
        if target is None:
            target = self.after
        if target is None:
            raise SystemExit(f"no transition for {value}")
        return target, skips


class Action:
    """The code of a rule."""

    reads = restore = False
    accept = None

    def __init__(self, text):
        for word in ("yystate", "yych", "yyaccept", "marker"):
            if word in text:
                raise SystemExit(f"{word} in an action")
        self.action = text


def read_states(code, bitmap):
    """The states by number, those re2rust put into the arm of the state before them by (number, place in the arm)."""
    lines = code.split("\n")
    starts = [i for i, line in enumerate(lines) if re.fullmatch(r" {12}\d+ => \{", line)]
    ends = starts[1:] + [len(lines)]
    states = {}
    for start, end in zip(starts, ends):
        number = int(lines[start].split()[0])
        if number != len([n for n in states if isinstance(n, int)]):
            raise SystemExit("the states are not numbered from 0 on")
        arm = lines[start + 1 : end]
        while not arm[-1].strip():
            arm.pop()
        # the code of a rule is indented with tabs; its closing brace is `\t},` or, after a transition, `\t}`
        action = None
        at = next((i for i, line in enumerate(arm) if line.startswith("\t")), None)
        if at is not None:
            if at > 0 and arm[at - 1] == " " * 16 + "{" and arm[-2:] == ["\t}", " " * 12 + "}"]:
                action, arm = arm[at:-2], arm[: at - 1]
            elif at == 0 and arm[-1] == "\t},":
                action, arm = arm[:-1], []
            else:
                raise SystemExit(f"state {number}: unexpected action")
        elif arm.pop() != " " * 12 + "}":
            raise SystemExit(f"state {number}: unexpected end")
        arm = "\n".join(arm) + "\n"
        cuts = sorted({0, *(m.start() for m in READ.finditer(arm))})
        parts = [arm[i:j] for i, j in zip(cuts, cuts[1:] + [len(arm)]) if arm[i:j].strip()]
        names = [number if i == 0 else (number, i) for i in range(len(parts) + (action is not None))]
        for i, part in enumerate(parts):
            states[names[i]] = State(part, bitmap, names[i + 1] if i + 1 < len(names) else None)
        if action is not None:
            states[names[-1]] = Action("\n".join(action))
    return states


# How many cells of a row are stored together: rows share the blocks they have in common.
BLOCK = 8

LOOP = """
        // The automaton: a state that ends a rule remembers its action and the place (`YYBACKUP`), reads a byte and
        // moves on; a number above the states is an action.
        let mut accept = 0;
        let mut state = 0;
        while state < READERS {
            if ACCEPT[state] != 0 {
                accept = ACCEPT[state];
                marker = cursor;
            }
            if s.lim.wrapping_sub(cursor) < usize::from(NEED[state]) {
                return EOI;
            }
            let class = usize::from(CLASS[usize::from(s.str[cursor])]);
            let block = usize::from(ROWS[state * WIDTH + class / BLOCK]);
            let next = BLOCKS[block * BLOCK + class % BLOCK];
            cursor = cursor.wrapping_add(usize::from(next / MOVE));
            state = usize::from(next % MOVE);
        }
        if state == BACKTRACK {
            cursor = marker;
            state = usize::from(accept);
        }
        match state {
@ARMS@            _ => unreachable!("the tables name only the actions above"),
        }
    }
}
"""


def share(rows, width):
    """The rows cut into blocks of `BLOCK` cells: the distinct blocks, and the blocks of each row."""
    blocks = []
    known = {}
    index = []
    for row in rows:
        row = row + [0] * (width * BLOCK - len(row))
        for at in range(0, len(row), BLOCK):
            block = tuple(row[at : at + BLOCK])
            if block not in known:
                known[block] = len(blocks)
                blocks.append(block)
            index.append(known[block])
    return blocks, index


def array(numbers):
    out, line = [], "   "
    for n in numbers:
        if len(line) + len(str(n)) + 2 > 120:
            out.append(line)
            line = "   "
        line += f" {n},"
    return "[\n" + "\n".join(out + [line]) + "\n]"


def main():
    """See the top of the file."""
    source, target = sys.argv[1:3]
    with open(source, encoding="utf-8", newline="") as fh:
        text = fh.read()
    if text.count(START) != 1 or text.count(END) != 1:
        raise SystemExit("expected one state machine")
    head, rest = text.split(START)
    code, tail = rest.split(END)
    machine = head.rindex("\n{\n")
    if not re.search(r"let mut yystate ?: usize = 0;", head[machine:]):
        raise SystemExit("expected the state machine to start in state 0")
    bitmap = re.search(r"let yybm: \[u8; (\d+)\] = \[([\d,\s]*)\];", head)
    bitmap = [int(n) for n in bitmap.group(2).replace(",", " ").split()] if bitmap else []
    states = read_states(code, bitmap)
    actions = [n for n, state in states.items() if isinstance(state, Action)]
    readers = [n for n, state in states.items() if state.reads]
    if states[0].accept is not None or readers[0] != 0:
        raise SystemExit("the first state does not read")
    restores = [n for n, state in states.items() if state.restore]
    if len(restores) != 1:
        raise SystemExit("expected one state that goes back to the marker")
    number = {n: i for i, n in enumerate(readers)}
    number.update({n: len(readers) + i for i, n in enumerate(actions)})
    backtrack = len(readers) + len(actions)
    number[restores[0]] = backtrack

    def follow(state, byte):
        """Where `byte`, read in `state`, leads: the number of a reader or an action, and whether it was consumed."""
        skips = 0
        while True:
            state, moved = states[state].decide(byte)
            skips += moved
            if skips > 1:
                raise SystemExit(f"state {state} moves twice")
            if state in number:
                return number[state], skips
            if skips and [step[0] for step in states[state].tree.root] != ["goto"]:
                raise SystemExit(f"state {state} decides on a byte that was consumed")

    accepts = {}
    for state in states.values():
        if state.accept is not None:
            goal, moved = states[restores[0]].decide(state.accept)
            while goal not in number:
                if [step[0] for step in states[goal].tree.root] != ["goto"]:
                    raise SystemExit(f"state {goal} decides after the marker without reading")
                goal, more = states[goal].decide(state.accept)
                moved += more
            if moved or not isinstance(states[goal], Action):
                raise SystemExit("the marker does not lead to an action")
            accepts[state.accept] = number[goal]

    table = [[follow(n, byte) for byte in range(256)] for n in readers]
    columns = list(zip(*table))
    classes = sorted(set(columns), key=columns.index)
    class_of = [classes.index(column) for column in columns]
    first = [class_of.index(k) for k in range(len(classes))]
    rows = [[goal | (moved << 15) for goal, moved in (row[byte] for byte in first)] for row in table]
    need = [states[n].need for n in readers]
    accept = [accepts[states[n].accept] if states[n].accept is not None else 0 for n in readers]
    width = -(-len(classes) // BLOCK)
    blocks, index = share(rows, width)

    # a state that goes back to the marker is only reached after a state that set it
    seen, todo = {0}, [0]
    while todo:
        i = todo.pop()
        if accept[i]:
            continue
        for cell in set(rows[i]):
            goal = cell & 0x7FFF
            if goal == backtrack:
                raise SystemExit(f"state {readers[i]} goes back to a marker that is not set")
            if goal < len(readers) and goal not in seen:
                seen.add(goal)
                todo.append(goal)

    # read the tables back
    for i, transitions in enumerate(table):
        for byte, (goal, moved) in enumerate(transitions):
            cell = blocks[index[i * width + class_of[byte] // BLOCK]][class_of[byte] % BLOCK]
            if (cell & 0x7FFF, cell >> 15) != (goal, moved):
                raise SystemExit(f"state {readers[i]}, byte {byte}: the tables are wrong")

    allow = "#[rustfmt::skip]\n"
    tables = [
        f"/// The states that read a byte; the numbers from here on are actions, the last one of which goes back to the\n"
        f"/// marker.\nconst READERS: usize = {len(readers)};\n",
        f"/// Bytes that no state tells apart have the same class.\n{allow}"
        f"static CLASS: [u8; 256] = {array(class_of)};\n",
        f"/// For each state: how many bytes it needs before the end of the input (`YYFILL`).\n{allow}"
        f"static NEED: [u8; {len(need)}] = {array(need)};\n",
        f"/// For each state: the action of the rule that has matched when it is reached, or 0.\n{allow}"
        f"static ACCEPT: [u16; {len(accept)}] = {array(accept)};\n",
        f"/// The cells of a block. A row has a cell for each class: where the byte leads, and [`MOVE`].\nconst BLOCK: usize = {BLOCK};\n",
        f"/// The blocks of a row.\nconst WIDTH: usize = {width};\n",
        f"/// For each state: the blocks its row consists of.\n{allow}"
        f"static ROWS: [u16; {len(index)}] = {array(index)};\n",
        f"/// The distinct blocks of all rows.\n{allow}"
        f"static BLOCKS: [u16; {BLOCK * len(blocks)}] = {array([cell for block in blocks for cell in block])};\n",
        "/// The bit of a cell that consumes the byte.\nconst MOVE: u16 = 0x8000;\n",
    ]

    # The function: the head up to the block with re2c's variables, the loop, the actions.
    arms = "".join(f"            {number[n]} => {{\n{states[n].action}\n" + " " * 12 + "}\n" for n in actions)
    # an action copied from an arm of its own ends in its brace and a comma
    arms = re.sub(r"\n\t\},?\n {12}\}\n", "\n            }\n", arms)
    function = head[:machine] + LOOP.replace("@ARMS@", arms).replace("BACKTRACK", str(backtrack)) + tail[tail.rindex("\n    }\n}\n") + len("\n    }\n}\n") :]
    at = function.index("/// Port of `")
    out = function[:at] + "\n".join(tables) + "\n" + function[at:]
    out = re.sub(r"\n{3,}", "\n\n", out).rstrip("\n") + "\n"
    with open(target, "w", encoding="utf-8", newline="\n") as fh:
        fh.write(out)
    size = 256 + len(need) + 2 * (len(accept) + len(index) + BLOCK * len(blocks))
    print(f"{target}: {len(readers)} states read, {len(actions)} act, {len(classes)} classes, {len(blocks)} blocks, "
          f"{size} bytes", file=sys.stderr)


if __name__ == "__main__":
    main()
