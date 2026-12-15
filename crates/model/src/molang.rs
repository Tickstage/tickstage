//! 关键帧数值的受限 Molang 子集。
//!
//! 支持：数字、`+ - * /`、括号、一元正负号、`query.anim_time`/`q.anim_time`（片段内秒）、
//! `query.life_time`/`q.life_time`（实例寿命秒）、`math.pi` 与
//! `math.sin/cos`（参数为度）、`abs/min/max/clamp/lerp/floor/ceil/round/sqrt/mod`。
//! 其余一律解析失败，由调用方生成 `molang_unsupported` 诊断；不会静默求值。

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Num(f32),
    AnimTime,
    LifeTime,
    Neg(Box<Expr>),
    Bin(Op, Box<Expr>, Box<Expr>),
    Call(Func, Vec<Expr>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Add,
    Sub,
    Mul,
    Div,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Func {
    Sin,
    Cos,
    Abs,
    Min,
    Max,
    Clamp,
    Lerp,
    Floor,
    Ceil,
    Round,
    Sqrt,
    Mod,
}

impl Func {
    fn lookup(name: &str) -> Option<(Func, usize)> {
        Some(match name {
            "sin" => (Func::Sin, 1),
            "cos" => (Func::Cos, 1),
            "abs" => (Func::Abs, 1),
            "min" => (Func::Min, 2),
            "max" => (Func::Max, 2),
            "clamp" => (Func::Clamp, 3),
            "lerp" => (Func::Lerp, 3),
            "floor" => (Func::Floor, 1),
            "ceil" => (Func::Ceil, 1),
            "round" => (Func::Round, 1),
            "sqrt" => (Func::Sqrt, 1),
            "mod" => (Func::Mod, 2),
            _ => return None,
        })
    }
}

/// 求值上下文，单位秒。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct EvalCtx {
    pub anim_time: f32,
    pub life_time: f32,
}

impl Expr {
    pub fn eval(&self, ctx: &EvalCtx) -> f32 {
        let v = match self {
            Expr::Num(v) => *v,
            Expr::AnimTime => ctx.anim_time,
            Expr::LifeTime => ctx.life_time,
            Expr::Neg(e) => -e.eval(ctx),
            Expr::Bin(op, a, b) => {
                let (a, b) = (a.eval(ctx), b.eval(ctx));
                match op {
                    Op::Add => a + b,
                    Op::Sub => a - b,
                    Op::Mul => a * b,
                    // Molang 除零结果为 0。
                    Op::Div => {
                        if b == 0.0 {
                            0.0
                        } else {
                            a / b
                        }
                    }
                }
            }
            Expr::Call(f, args) => {
                let a: Vec<f32> = args.iter().map(|e| e.eval(ctx)).collect();
                match f {
                    Func::Sin => a[0].to_radians().sin(),
                    Func::Cos => a[0].to_radians().cos(),
                    Func::Abs => a[0].abs(),
                    Func::Min => a[0].min(a[1]),
                    Func::Max => a[0].max(a[1]),
                    Func::Clamp => a[0].max(a[1]).min(a[2]),
                    Func::Lerp => a[0] + (a[1] - a[0]) * a[2],
                    Func::Floor => a[0].floor(),
                    Func::Ceil => a[0].ceil(),
                    Func::Round => a[0].round(),
                    Func::Sqrt => a[0].max(0.0).sqrt(),
                    Func::Mod => {
                        if a[1] == 0.0 {
                            0.0
                        } else {
                            a[0] % a[1]
                        }
                    }
                }
            }
        };
        if v.is_finite() {
            v
        } else {
            0.0
        }
    }

    pub fn constant(&self) -> Option<f32> {
        match self {
            Expr::Num(v) => Some(*v),
            _ if !self.depends_on_time() => Some(self.eval(&EvalCtx::default())),
            _ => None,
        }
    }

    pub fn depends_on_time(&self) -> bool {
        match self {
            Expr::Num(_) => false,
            Expr::AnimTime | Expr::LifeTime => true,
            Expr::Neg(e) => e.depends_on_time(),
            Expr::Bin(_, a, b) => a.depends_on_time() || b.depends_on_time(),
            Expr::Call(_, args) => args.iter().any(Expr::depends_on_time),
        }
    }

    pub fn uses_life_time(&self) -> bool {
        match self {
            Expr::LifeTime => true,
            Expr::Num(_) | Expr::AnimTime => false,
            Expr::Neg(e) => e.uses_life_time(),
            Expr::Bin(_, a, b) => a.uses_life_time() || b.uses_life_time(),
            Expr::Call(_, args) => args.iter().any(Expr::uses_life_time),
        }
    }
}

/// 解析一个表达式。空串按 Blockbench 约定视为 0。
pub fn parse(src: &str) -> Result<Expr, String> {
    let s = src.trim().trim_end_matches(';').trim().to_ascii_lowercase();
    if s.is_empty() {
        return Ok(Expr::Num(0.0));
    }
    if let Ok(v) = s.parse::<f32>() {
        return if v.is_finite() { Ok(Expr::Num(v)) } else { Err(format!("非有限数 `{src}`")) };
    }
    let tokens = lex(&s)?;
    let mut p = Parser { t: &tokens, i: 0 };
    let e = p.expr()?;
    if p.i != tokens.len() {
        return Err(format!("多余的内容：`{}`", tokens[p.i..].iter().map(Tok::text).collect::<Vec<_>>().join(" ")));
    }
    Ok(e)
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f32),
    Ident(String),
    Sym(char),
}

impl Tok {
    fn text(&self) -> String {
        match self {
            Tok::Num(v) => v.to_string(),
            Tok::Ident(s) => s.clone(),
            Tok::Sym(c) => c.to_string(),
        }
    }
}

fn lex(s: &str) -> Result<Vec<Tok>, String> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i] as char;
        if c.is_ascii_whitespace() {
            i += 1;
        } else if c.is_ascii_digit() || (c == '.' && i + 1 < b.len() && (b[i + 1] as char).is_ascii_digit()) {
            let st = i;
            while i < b.len() && ((b[i] as char).is_ascii_digit() || b[i] == b'.') {
                i += 1;
            }
            if i < b.len() && (b[i] == b'e') {
                i += 1;
                if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
                    i += 1;
                }
                while i < b.len() && (b[i] as char).is_ascii_digit() {
                    i += 1;
                }
            }
            // Molang 允许 `1.5f` 这类后缀。
            let num = &s[st..i];
            if i < b.len() && b[i] == b'f' {
                i += 1;
            }
            out.push(Tok::Num(num.parse().map_err(|_| format!("无法解析数字 `{num}`"))?));
        } else if c.is_ascii_alphabetic() || c == '_' {
            let st = i;
            while i < b.len() && ((b[i] as char).is_ascii_alphanumeric() || b[i] == b'_' || b[i] == b'.') {
                i += 1;
            }
            out.push(Tok::Ident(s[st..i].to_string()));
        } else if "+-*/(),".contains(c) {
            out.push(Tok::Sym(c));
            i += 1;
        } else {
            return Err(format!("不支持的运算符或字符 `{c}`（受限子集只含四则运算、括号与 math.* 函数）"));
        }
    }
    Ok(out)
}

struct Parser<'a> {
    t: &'a [Tok],
    i: usize,
}

impl Parser<'_> {
    fn peek_sym(&self, c: char) -> bool {
        matches!(self.t.get(self.i), Some(Tok::Sym(x)) if *x == c)
    }
    fn expect(&mut self, c: char) -> Result<(), String> {
        if self.peek_sym(c) {
            self.i += 1;
            Ok(())
        } else {
            Err(format!("缺少 `{c}`"))
        }
    }
    fn expr(&mut self) -> Result<Expr, String> {
        let mut lhs = self.term()?;
        loop {
            let op = if self.peek_sym('+') {
                Op::Add
            } else if self.peek_sym('-') {
                Op::Sub
            } else {
                return Ok(lhs);
            };
            self.i += 1;
            let rhs = self.term()?;
            lhs = Expr::Bin(op, Box::new(lhs), Box::new(rhs));
        }
    }
    fn term(&mut self) -> Result<Expr, String> {
        let mut lhs = self.unary()?;
        loop {
            let op = if self.peek_sym('*') {
                Op::Mul
            } else if self.peek_sym('/') {
                Op::Div
            } else {
                return Ok(lhs);
            };
            self.i += 1;
            let rhs = self.unary()?;
            lhs = Expr::Bin(op, Box::new(lhs), Box::new(rhs));
        }
    }
    fn unary(&mut self) -> Result<Expr, String> {
        if self.peek_sym('-') {
            self.i += 1;
            return Ok(match self.unary()? {
                Expr::Num(v) => Expr::Num(-v),
                e => Expr::Neg(Box::new(e)),
            });
        }
        if self.peek_sym('+') {
            self.i += 1;
            return self.unary();
        }
        self.atom()
    }
    fn atom(&mut self) -> Result<Expr, String> {
        match self.t.get(self.i).cloned() {
            Some(Tok::Num(v)) => {
                self.i += 1;
                Ok(Expr::Num(v))
            }
            Some(Tok::Sym('(')) => {
                self.i += 1;
                let e = self.expr()?;
                self.expect(')')?;
                Ok(e)
            }
            Some(Tok::Ident(name)) => {
                self.i += 1;
                match name.as_str() {
                    "q.anim_time" | "query.anim_time" => return Ok(Expr::AnimTime),
                    "q.life_time" | "query.life_time" => return Ok(Expr::LifeTime),
                    "math.pi" => return Ok(Expr::Num(std::f32::consts::PI)),
                    _ => {}
                }
                let Some(fname) = name.strip_prefix("math.") else {
                    return Err(format!("无法计算的标识符 `{name}`（只支持 q.anim_time、q.life_time 与 math.*）"));
                };
                let Some((func, arity)) = Func::lookup(fname) else {
                    return Err(format!("不支持的函数 `{name}`"));
                };
                self.expect('(')?;
                let mut args = Vec::new();
                if !self.peek_sym(')') {
                    loop {
                        args.push(self.expr()?);
                        if self.peek_sym(',') {
                            self.i += 1;
                        } else {
                            break;
                        }
                    }
                }
                self.expect(')')?;
                if args.len() != arity {
                    return Err(format!("`{name}` 需要 {arity} 个参数，实际 {}", args.len()));
                }
                Ok(Expr::Call(func, args))
            }
            Some(t) => Err(format!("意外的 `{}`", t.text())),
            None => Err("表达式意外结束".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(s: &str, anim: f32, life: f32) -> f32 {
        parse(s).unwrap().eval(&EvalCtx { anim_time: anim, life_time: life })
    }

    #[test]
    fn basic() {
        assert_eq!(ev("12.5", 0.0, 0.0), 12.5);
        assert_eq!(ev("", 0.0, 0.0), 0.0);
        assert_eq!(ev("-(2+3)*4", 0.0, 0.0), -20.0);
        assert_eq!(ev("q.life_time*16", 0.0, 0.5), 8.0);
        assert_eq!(ev("Query.Life_Time * -0.25", 0.0, 2.0), -0.5);
        assert!((ev("math.sin(q.anim_time*90)", 1.0, 0.0) - 1.0).abs() < 1e-6);
        assert_eq!(ev("math.clamp(5, 0, 1)", 0.0, 0.0), 1.0);
        assert_eq!(ev("1/0", 0.0, 0.0), 0.0);
    }

    #[test]
    fn rejects_unsupported() {
        assert!(parse("v.speed*2").is_err());
        assert!(parse("q.anim_time > 1 ? 1 : 0").is_err());
        assert!(parse("math.random(0,1)").is_err());
        assert!(parse("(1+2").is_err());
    }
}
