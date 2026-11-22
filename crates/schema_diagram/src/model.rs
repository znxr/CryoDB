use std::collections::{HashMap, VecDeque};

pub const BOX_W: f32 = 240.;
pub const HEADER: f32 = 30.;
pub const ROW: f32 = 21.;
pub const PAD: f32 = 6.;
pub const MAX_ROWS: usize = 24;
const LAYER_GAP: f32 = 110.;
const STACK_GAP: f32 = 36.;
const BLOCK_GAP: f32 = 160.;
const WRAP_WIDTH: f32 = 3_200.;

#[derive(Clone, Debug, PartialEq)]
pub struct DiagramColumn {
    pub name: String,
    pub ty: String,
    pub key: bool,
    pub link: bool,
    pub nullable: bool,
    pub unique: bool,
    pub indexed: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DiagramTable {
    pub schema: String,
    pub name: String,
    pub columns: Vec<DiagramColumn>,
}

impl DiagramTable {
    pub fn key(&self) -> String {
        if self.schema.is_empty() {
            self.name.clone()
        } else {
            format!("{}.{}", self.schema, self.name)
        }
    }

    pub fn shown_rows(&self) -> usize {
        self.columns.len().min(MAX_ROWS)
    }

    pub fn hidden_rows(&self) -> usize {
        self.columns.len().saturating_sub(MAX_ROWS)
    }

    pub fn height(&self) -> f32 {
        let rows = self.shown_rows() + usize::from(self.hidden_rows() > 0);
        HEADER + rows.max(1) as f32 * ROW + PAD
    }

    pub fn row_y(&self, row: usize) -> f32 {
        HEADER + PAD / 2. + row.min(self.shown_rows().saturating_sub(1)) as f32 * ROW + ROW / 2.
    }

    pub fn column(&self, name: &str) -> Option<usize> {
        self.columns
            .iter()
            .position(|column| column.name.eq_ignore_ascii_case(name))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DiagramEdge {
    pub from: usize,
    pub to: usize,
    pub from_row: usize,
    pub to_row: usize,
    pub optional: bool,
    pub one_to_one: bool,
    pub label: String,
}

pub fn components(count: usize, edges: &[DiagramEdge]) -> Vec<Vec<usize>> {
    let mut adjacency = vec![Vec::new(); count];
    for edge in edges {
        if edge.from != edge.to {
            adjacency[edge.from].push(edge.to);
            adjacency[edge.to].push(edge.from);
        }
    }
    let mut seen = vec![false; count];
    let mut groups = Vec::new();
    let mut order: Vec<usize> = (0..count).collect();
    order.sort_by_key(|node| std::cmp::Reverse(adjacency[*node].len()));
    for start in order {
        if seen[start] {
            continue;
        }
        seen[start] = true;
        let mut group = vec![start];
        let mut queue = VecDeque::from([start]);
        while let Some(node) = queue.pop_front() {
            let mut next: Vec<usize> = adjacency[node]
                .iter()
                .copied()
                .filter(|other| !seen[*other])
                .collect();
            next.sort_by_key(|other| std::cmp::Reverse(adjacency[*other].len()));
            next.dedup();
            for other in next {
                if !seen[other] {
                    seen[other] = true;
                    group.push(other);
                    queue.push_back(other);
                }
            }
        }
        groups.push(group);
    }
    groups.sort_by_key(|group| std::cmp::Reverse(group.len()));
    groups
}

fn layers(group: &[usize], edges: &[DiagramEdge]) -> Vec<Vec<usize>> {
    let mut adjacency: HashMap<usize, Vec<usize>> = HashMap::new();
    for edge in edges {
        if edge.from != edge.to && group.contains(&edge.from) && group.contains(&edge.to) {
            adjacency.entry(edge.from).or_default().push(edge.to);
            adjacency.entry(edge.to).or_default().push(edge.from);
        }
    }
    let root = group[0];
    let mut depth: HashMap<usize, usize> = HashMap::from([(root, 0)]);
    let mut queue = VecDeque::from([root]);
    while let Some(node) = queue.pop_front() {
        let level = depth[&node];
        for other in adjacency.get(&node).cloned().unwrap_or_default() {
            if let std::collections::hash_map::Entry::Vacant(entry) = depth.entry(other) {
                entry.insert(level + 1);
                queue.push_back(other);
            }
        }
    }
    let count = depth.values().copied().max().unwrap_or(0) + 1;
    let mut layers = vec![Vec::new(); count];
    for node in group {
        layers[depth.get(node).copied().unwrap_or(0)].push(*node);
    }
    for ix in 1..layers.len() {
        let previous = layers[ix - 1].clone();
        let position = |node: &usize| -> f32 {
            let parents: Vec<f32> = adjacency
                .get(node)
                .into_iter()
                .flatten()
                .filter_map(|other| previous.iter().position(|candidate| candidate == other))
                .map(|position| position as f32)
                .collect();
            if parents.is_empty() {
                f32::MAX
            } else {
                parents.iter().sum::<f32>() / parents.len() as f32
            }
        };
        layers[ix].sort_by(|a, b| position(a).total_cmp(&position(b)));
    }
    layers
}

pub fn auto_layout(tables: &[DiagramTable], edges: &[DiagramEdge]) -> Vec<(f32, f32)> {
    let mut positions = vec![(0., 0.); tables.len()];
    let groups = components(tables.len(), edges);
    let (mut cursor_x, mut cursor_y, mut row_height) = (0f32, 0f32, 0f32);
    let mut singles = Vec::new();
    for group in &groups {
        if group.len() == 1 {
            singles.push(group[0]);
            continue;
        }
        let layers = layers(group, edges);
        let block_height = layers
            .iter()
            .map(|layer| {
                layer
                    .iter()
                    .map(|node| tables[*node].height() + STACK_GAP)
                    .sum::<f32>()
            })
            .fold(0., f32::max);
        let block_width = layers.len() as f32 * (BOX_W + LAYER_GAP) - LAYER_GAP;
        if cursor_x > 0. && cursor_x + block_width > WRAP_WIDTH {
            cursor_x = 0.;
            cursor_y += row_height + BLOCK_GAP;
            row_height = 0.;
        }
        for (column, layer) in layers.iter().enumerate() {
            let height: f32 = layer
                .iter()
                .map(|node| tables[*node].height() + STACK_GAP)
                .sum();
            let mut y = cursor_y + (block_height - height) / 2.;
            for node in layer {
                positions[*node] = (cursor_x + column as f32 * (BOX_W + LAYER_GAP), y);
                y += tables[*node].height() + STACK_GAP;
            }
        }
        cursor_x += block_width + BLOCK_GAP;
        row_height = row_height.max(block_height);
    }
    if !singles.is_empty() {
        let columns = ((singles.len() as f32).sqrt().ceil() as usize).max(1);
        let start_y = if cursor_x > 0. || cursor_y > 0. {
            cursor_y + row_height + BLOCK_GAP
        } else {
            0.
        };
        let mut heights = vec![start_y; columns];
        for (ix, node) in singles.iter().enumerate() {
            let column = ix % columns;
            positions[*node] = (column as f32 * (BOX_W + LAYER_GAP / 2.), heights[column]);
            heights[column] += tables[*node].height() + STACK_GAP;
        }
    }
    positions
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub fn to_svg(
    tables: &[DiagramTable],
    positions: &[(f32, f32)],
    edges: &[DiagramEdge],
    annotations: &[crate::annotations::Annotation],
) -> String {
    let margin = 40.;
    let (mut left, mut top, mut right, mut bottom) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for (table, (x, y)) in tables.iter().zip(positions) {
        left = left.min(*x);
        top = top.min(*y);
        right = right.max(x + BOX_W);
        bottom = bottom.max(y + table.height());
    }
    for note in annotations {
        left = left.min(note.x);
        top = top.min(note.y);
        right = right.max(note.x + note.w);
        bottom = bottom.max(note.y + note.h);
    }
    if tables.is_empty() && annotations.is_empty() {
        (left, top, right, bottom) = (0., 0., 100., 100.);
    }
    let width = right - left + margin * 2.;
    let height = bottom - top + margin * 2.;
    let shift = |x: f32, y: f32| (x - left + margin, y - top + margin);
    let mut out = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width:.0}\" height=\"{height:.0}\" viewBox=\"0 0 {width:.0} {height:.0}\" font-family=\"Inter, Helvetica, Arial, sans-serif\" font-size=\"12\">\n<rect width=\"100%\" height=\"100%\" fill=\"#ffffff\"/>\n"
    );
    out.push_str(&crate::annotations::svg_areas(annotations, shift));
    for edge in edges {
        let (from, to) = (&tables[edge.from], &tables[edge.to]);
        let (fx, fy) = positions[edge.from];
        let (tx, ty) = positions[edge.to];
        let rightward = tx + BOX_W / 2. >= fx + BOX_W / 2.;
        let looped = edge.from == edge.to || (tx - fx).abs() < BOX_W;
        let (sx, ex) = if looped {
            (fx + BOX_W, tx + BOX_W)
        } else if rightward {
            (fx + BOX_W, tx)
        } else {
            (fx, tx + BOX_W)
        };
        let (sx, sy) = shift(sx, fy + from.row_y(edge.from_row));
        let (ex, ey) = shift(ex, ty + to.row_y(edge.to_row));
        let bend = ((ex - sx).abs() / 2.).max(40.);
        let direction = if rightward { 1. } else { -1. };
        let (c1, c2) = if looped {
            (sx + 60., ex + 60.)
        } else {
            (sx + bend * direction, ex - bend * direction)
        };
        out.push_str(&format!(
            "<path d=\"M{sx:.1},{sy:.1} C{:.1},{sy:.1} {:.1},{ey:.1} {ex:.1},{ey:.1}\" fill=\"none\" stroke=\"#8a8fa3\" stroke-width=\"1.3\"{}/>\n",
            c1,
            c2,
            if edge.optional { " stroke-dasharray=\"5 4\"" } else { "" }
        ));
    }
    for (table, (x, y)) in tables.iter().zip(positions) {
        let (x, y) = shift(*x, *y);
        let h = table.height();
        out.push_str(&format!(
            "<g><rect x=\"{x:.1}\" y=\"{y:.1}\" width=\"{BOX_W}\" height=\"{h:.1}\" rx=\"6\" fill=\"#f7f7fb\" stroke=\"#c9cbd6\"/>\n<rect x=\"{x:.1}\" y=\"{y:.1}\" width=\"{BOX_W}\" height=\"{HEADER}\" rx=\"6\" fill=\"#e7e5fb\"/>\n<text x=\"{:.1}\" y=\"{:.1}\" font-weight=\"600\" fill=\"#1d1d29\">{}</text>\n",
            x + 10.,
            y + 19.,
            escape(&table.key())
        ));
        for (row, column) in table.columns.iter().take(MAX_ROWS).enumerate() {
            let cy = y + table.row_y(row) + 4.;
            let marker = if column.key {
                "PK "
            } else if column.link {
                "FK "
            } else {
                ""
            };
            out.push_str(&format!(
                "<text x=\"{:.1}\" y=\"{cy:.1}\" fill=\"#30313d\">{}{}</text><text x=\"{:.1}\" y=\"{cy:.1}\" text-anchor=\"end\" fill=\"#8a8fa3\">{}</text>\n",
                x + 10.,
                escape(marker),
                escape(&column.name),
                x + BOX_W - 10.,
                escape(&column.ty)
            ));
        }
        if table.hidden_rows() > 0 {
            out.push_str(&format!(
                "<text x=\"{:.1}\" y=\"{:.1}\" fill=\"#8a8fa3\">+{} more</text>\n",
                x + 10.,
                y + table.row_y(MAX_ROWS) + ROW + 4.,
                table.hidden_rows()
            ));
        }
        out.push_str("</g>\n");
    }
    out.push_str(&crate::annotations::svg_notes(annotations, shift));
    out.push_str("</svg>\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(name: &str) -> DiagramTable {
        DiagramTable {
            schema: String::new(),
            name: name.into(),
            columns: vec![DiagramColumn {
                name: "id".into(),
                ty: "int".into(),
                key: true,
                link: false,
                nullable: false,
                unique: false,
                indexed: false,
            }],
        }
    }

    fn edge(from: usize, to: usize) -> DiagramEdge {
        DiagramEdge {
            from,
            to,
            from_row: 0,
            to_row: 0,
            optional: false,
            one_to_one: false,
            label: String::new(),
        }
    }

    #[test]
    fn related_tables_share_a_block_and_singles_go_last() {
        let tables: Vec<_> = ["orders", "customers", "items", "products", "logs"]
            .into_iter()
            .map(table)
            .collect();
        let edges = vec![edge(0, 1), edge(2, 0), edge(2, 3)];
        let groups = components(tables.len(), &edges);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].len(), 4);
        let positions = auto_layout(&tables, &edges);
        let block_bottom = positions[..4]
            .iter()
            .map(|(_, y)| *y)
            .fold(f32::MIN, f32::max);
        assert!(positions[4].1 > block_bottom);
        let distinct_x: std::collections::BTreeSet<i32> =
            positions[..4].iter().map(|(x, _)| *x as i32).collect();
        assert!(distinct_x.len() >= 2);
    }

    #[test]
    fn svg_has_every_table() {
        let tables = vec![table("a<b"), table("c")];
        let svg = to_svg(&tables, &[(0., 0.), (300., 0.)], &[edge(0, 1)], &[]);
        assert!(svg.contains("a&lt;b"));
        assert!(svg.contains("<path"));
        assert!(svg.starts_with("<svg"));
    }

    #[test]
    fn stacked_tables_link_on_their_right_side() {
        let tables = vec![table("orders"), table("customers")];
        let svg = to_svg(&tables, &[(0., 0.), (20., 200.)], &[edge(0, 1)], &[]);
        let path = svg
            .split("<path d=\"M")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .unwrap();
        let numbers: Vec<f32> = path
            .split([',', ' ', 'C'])
            .filter(|part| !part.is_empty())
            .map(|part| part.parse().unwrap())
            .collect();
        let (start_x, end_x) = (numbers[0], numbers[6]);
        assert!(end_x - start_x == 20.);
        assert!(numbers[2] > start_x && numbers[4] > end_x);
    }
}
