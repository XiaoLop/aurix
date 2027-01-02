import ast
import operator
from decimal import Decimal, DecimalException, DivisionByZero, Underflow, localcontext

from xl_tools_runtime.protocol import PluginError


OPERATORS = {
    ast.Add: operator.add,
    ast.Sub: operator.sub,
    ast.Mult: operator.mul,
    ast.Div: operator.truediv,
    ast.Mod: operator.mod,
    ast.Pow: operator.pow,
}
UNARY_OPERATORS = {ast.UAdd: operator.pos, ast.USub: operator.neg}
TRANSLATION = str.maketrans(
    "０１２３４５６７８９．（）＋－＊／％＾＝Ｅｅ×÷−",
    "0123456789.()+-*/%^=Ee*/-",
)
ALLOWED_CHARACTERS = frozenset("0123456789.()+-*/%^eE ")
MAX_FORMULA_LENGTH = 256


def evaluate(node, expression):
    if isinstance(node, ast.Constant) and type(node.value) in (int, float):
        return Decimal(ast.get_source_segment(expression, node))
    if isinstance(node, ast.UnaryOp) and type(node.op) in UNARY_OPERATORS:
        return UNARY_OPERATORS[type(node.op)](evaluate(node.operand, expression))
    if isinstance(node, ast.BinOp) and type(node.op) in OPERATORS:
        left = evaluate(node.left, expression)
        right = evaluate(node.right, expression)
        if isinstance(node.op, (ast.Div, ast.Mod)) and right.is_zero():
            raise DivisionByZero
        if isinstance(node.op, ast.Pow) and abs(right) > 1000:
            raise PluginError("乘方的指数绝对值不能超过 1000。")
        return OPERATORS[type(node.op)](left, right)
    raise SyntaxError


def run(command_id, attachments, input, params, progress):
    if command_id != "calculate" or attachments:
        return ""
    query = input.strip()
    if len(query) > MAX_FORMULA_LENGTH:
        raise PluginError("公式最多支持 256 个字符。")
    expression = query.translate(TRANSLATION)
    explicit_formula = expression.startswith("=")
    expression = " ".join(expression.removeprefix("=").split())
    if not expression or not set(expression) <= ALLOWED_CHARACTERS:
        return ""
    expression = expression.replace("^", "**")

    try:
        root = ast.parse(expression, mode="eval").body
        if not explicit_formula and isinstance(root, ast.Constant):
            return ""
        with localcontext() as context:
            context.prec = 28
            context.Emax = 999
            context.Emin = -999
            context.traps[Underflow] = True
            result = evaluate(root, expression).normalize()
            if not result.is_finite():
                raise DecimalException
            if result.is_zero():
                return "0"
            return format(result, "f") if -12 <= result.adjusted() <= 20 else str(result)
    except SyntaxError:
        return ""
    except DivisionByZero:
        raise PluginError("不能除以零。") from None
    except DecimalException:
        raise PluginError("计算超出支持范围或无实数结果。") from None
