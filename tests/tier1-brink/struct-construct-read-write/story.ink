STRUCT Point = #{
    x: float,
    y: float,
}

STRUCT Line = #{
    start: Point,
    end: Point,
}

VAR p: Point = Point#{x: 0.0, y: 0.0}
VAR pts: Array<Point> = #[]
VAR seg: Line = Line#{start: Point#{x: 0.0, y: 0.0}, end: Point#{x: 0.0, y: 0.0}}

~ {
    p = Point#{y: 2.0, x: 1.0}
    p.x = 9.0
    pts = #[Point#{x: 1.0, y: 1.0}, Point#{x: 2.0, y: 2.0}]
    seg = Line#{start: Point#{x: 0.0, y: 0.0}, end: Point#{x: 5.0, y: 5.0}}
}

{p.x} {p.y}
{pts[0].x} {pts[1].x}
{seg.start.x} {seg.end.y}
-> DONE
