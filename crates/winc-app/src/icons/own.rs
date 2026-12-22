//! 图标集之外的线条图标：笔画按图标集的格式定义，画在 24 格的网格上，笔宽 2 格，圆头描边。

use std::fmt::{self, Write};

use cpui_icons::Shape;

use super::Icon;

/// 线条图标：图标集里的图标，或 [`OwnIcon`] 中的图标。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineIcon {
    /// 图标集里的图标。
    Set(Icon),
    /// 图标集没有的图标。
    Own(OwnIcon),
}

/// 图标集没有的线条图标。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnIcon {
    /// 锤子：锤头自左上斜向右下，左上端为平的锤面，右下端收窄，锤柄自锤头中部伸向左下方。
    Hammer,
    /// 清单：左侧上下两个勾，右侧三条横线。
    Checklist,
    /// 调试：甲虫。
    Debug,
    /// 调试暂停。
    DebugPause,
    /// 单步跳过。
    StepOver,
    /// 步入函数。
    StepIn,
    /// 步出函数。
    StepOut,
}

impl OwnIcon {
    /// 返回图标的笔画，坐标以网格的格为单位。
    pub(super) fn shapes(self) -> &'static [Shape] {
        match self {
            OwnIcon::Hammer => HAMMER,
            OwnIcon::Checklist => CHECKLIST,
            OwnIcon::Debug => DEBUG,
            OwnIcon::DebugPause => DEBUG_PAUSE,
            OwnIcon::StepOver => STEP_OVER,
            OwnIcon::StepIn => STEP_IN,
            OwnIcon::StepOut => STEP_OUT,
        }
    }
}

impl LineIcon {
    /// 把图标写成 SVG 文档，笔画取当前文字颜色（`currentColor`），格式与图标集输出的相同。
    ///
    /// # Errors
    ///
    /// 返回 `out` 写入时的错误。
    pub fn write_svg(self, out: &mut impl Write) -> fmt::Result {
        let parts = match self {
            LineIcon::Set(icon) => return icon.write_svg(out),
            LineIcon::Own(own) => own.shapes(),
        };
        write!(
            out,
            concat!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="{grid}" height="{grid}" "#,
                r#"viewBox="0 0 {grid} {grid}" fill="none" stroke="currentColor" "#,
                r#"stroke-width="{width}" stroke-linecap="round" stroke-linejoin="round">"#,
            ),
            grid = cpui_icons::GRID,
            width = cpui_icons::STROKE_WIDTH,
        )?;
        for part in parts {
            match *part {
                Shape::Line {
                    from: (x1, y1),
                    to: (x2, y2),
                } => write!(out, r#"<line x1="{x1}" y1="{y1}" x2="{x2}" y2="{y2}"/>"#)?,
                Shape::Circle {
                    center: (x, y),
                    radius,
                } => write!(out, r#"<circle cx="{x}" cy="{y}" r="{radius}"/>"#)?,
                Shape::Arc {
                    center: (x, y),
                    radius,
                    start,
                    end,
                } => {
                    let point = |degrees: f32| {
                        let (sin, cos) = degrees.to_radians().sin_cos();
                        (x + radius * cos, y + radius * sin)
                    };
                    let ((x0, y0), (x1, y1)) = (point(start), point(end));
                    let large = u8::from(end - start > 180.0);
                    write!(
                        out,
                        r#"<path d="M{x0} {y0}A{radius} {radius} 0 {large} 1 {x1} {y1}"/>"#
                    )?;
                }
            }
        }
        out.write_str("</svg>")
    }
}

const fn line(from: (f32, f32), to: (f32, f32)) -> Shape {
    Shape::Line { from, to }
}

const fn arc(center: (f32, f32), radius: f32, start: f32, end: f32) -> Shape {
    Shape::Arc {
        center,
        radius,
        start,
        end,
    }
}

/// 锤子的笔画。锤头是转过 45 度、长 14 格、宽 5.5 格的长方形，锤面一端的两角取 1.25 格的圆角，
/// 另一端两角削去。锤柄宽 4 格，与图标集扳手的柄同宽，末端为半圆。
const HAMMER: &[Shape] = &[
    // 锤面及其两端的圆角。
    arc((11.992, 4.2), 1.25, 225.0, 315.0),
    line((11.108, 3.316), (8.987, 5.438)),
    arc((9.871, 6.322), 1.25, 135.0, 225.0),
    // 锤头的上下两边。
    line((12.876, 3.316), (19.558, 10.0)),
    line((8.987, 7.206), (15.669, 13.888)),
    // 收窄的一端。
    line((19.558, 10.0), (20.725, 13.499)),
    line((15.669, 13.888), (19.17, 15.054)),
    line((20.725, 13.499), (19.17, 15.054)),
    // 锤柄。
    line((11.639, 9.857), (3.861, 17.635)),
    line((14.467, 12.686), (6.689, 20.464)),
    arc((5.275, 19.05), 2.0, 45.0, 225.0),
];

/// 清单的笔画。两个勾分别与第一、第三条横线对齐，整体在网格中居中。
const CHECKLIST: &[Shape] = &[
    line((3.5, 6.5), (5.5, 8.5)),
    line((5.5, 8.5), (9.5, 4.5)),
    line((3.5, 17.5), (5.5, 19.5)),
    line((5.5, 19.5), (9.5, 15.5)),
    line((13.0, 6.5), (20.5, 6.5)),
    line((13.0, 12.0), (20.5, 12.0)),
    line((13.0, 17.5), (20.5, 17.5)),
];

const DEBUG: &[Shape] = &[
    line((8.0, 2.5), (10.0, 5.0)),
    line((16.0, 2.5), (14.0, 5.0)),
    arc((12.0, 8.5), 4.0, 180.0, 360.0),
    line((6.5, 8.5), (17.5, 8.5)),
    line((6.5, 8.5), (6.5, 15.0)),
    line((17.5, 8.5), (17.5, 15.0)),
    arc((12.0, 15.0), 5.5, 0.0, 180.0),
    line((12.0, 12.5), (12.0, 20.5)),
    line((3.0, 6.0), (6.5, 9.5)),
    line((21.0, 6.0), (17.5, 9.5)),
    line((2.0, 13.0), (6.5, 13.0)),
    line((22.0, 13.0), (17.5, 13.0)),
    line((3.0, 20.0), (7.0, 17.0)),
    line((21.0, 20.0), (17.0, 17.0)),
];

const DEBUG_PAUSE: &[Shape] = &[
    line((7.5, 4.0), (7.5, 20.0)),
    line((16.5, 4.0), (16.5, 20.0)),
];

// 小圆标记当前栈帧。弧线越过小圆，竖直箭头分别朝向和离开小圆。
const STEP_OVER: &[Shape] = &[
    arc((12.0, 14.0), 9.0, 180.0, 360.0),
    line((21.0, 14.0), (15.0, 11.0)),
    line((21.0, 14.0), (22.0, 7.5)),
    Shape::Circle {
        center: (12.0, 17.5),
        radius: 2.0,
    },
];

const STEP_IN: &[Shape] = &[
    line((12.0, 2.5), (12.0, 13.0)),
    line((6.5, 7.5), (12.0, 13.0)),
    line((17.5, 7.5), (12.0, 13.0)),
    Shape::Circle {
        center: (12.0, 19.0),
        radius: 2.0,
    },
];

const STEP_OUT: &[Shape] = &[
    line((12.0, 2.5), (12.0, 13.0)),
    line((6.5, 8.0), (12.0, 2.5)),
    line((17.5, 8.0), (12.0, 2.5)),
    Shape::Circle {
        center: (12.0, 19.0),
        radius: 2.0,
    },
];
