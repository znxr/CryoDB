use std::{collections::HashMap, time::Duration};

use domain::{Column, ColumnDefinition, ColumnType, DriverKind, ResultSet, Value};

use crate::{schema_compare::column_type, transfer::insert_statements};

pub const MAX_ROWS: usize = 10_000;
const BATCH: usize = 200;

const FIRST: [&str; 16] = [
    "Ada", "Linus", "Grace", "Alan", "Marie", "Diego", "Sofía", "Kenji", "Amara", "Noor", "Ivan",
    "Lucía", "Omar", "Ingrid", "Mateo", "Priya",
];
const LAST: [&str; 16] = [
    "Lovelace", "Torvalds", "Hopper", "Turing", "Curie", "Rivera", "Navarro", "Tanaka", "Okafor",
    "Haddad", "Petrov", "Moreno", "Farouk", "Larsen", "Castro", "Sharma",
];
const CITIES: [&str; 12] = [
    "Santiago", "Lisbon", "Osaka", "Nairobi", "Toronto", "Berlin", "Lima", "Oslo", "Mumbai",
    "Dublin", "Seoul", "Porto",
];
const COUNTRIES: [&str; 12] = [
    "Chile",
    "Portugal",
    "Japan",
    "Kenya",
    "Canada",
    "Germany",
    "Peru",
    "Norway",
    "India",
    "Ireland",
    "South Korea",
    "Brazil",
];
const WORDS: [&str; 20] = [
    "amber", "river", "quiet", "signal", "harbor", "copper", "meadow", "pixel", "north", "ember",
    "linen", "orbit", "cedar", "salt", "prism", "velvet", "garden", "echo", "marble", "drift",
];
const STATUSES: [&str; 5] = ["active", "pending", "paused", "done", "cancelled"];
const COLORS: [&str; 8] = [
    "red", "blue", "green", "amber", "violet", "teal", "gray", "pink",
];

pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed ^ 0x9e37_79b9_7f4a_7c15 | 1)
    }

    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, limit: u64) -> u64 {
        self.next() % limit.max(1)
    }

    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.below(items.len() as u64) as usize]
    }

    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

fn length_limit(data_type: &str) -> Option<usize> {
    let lower = data_type.to_ascii_lowercase();
    if !(lower.contains("char") || lower.contains("string")) {
        return None;
    }
    let inner = lower.split_once('(')?.1.split(')').next()?;
    inner.split(',').next()?.trim().parse().ok()
}

fn clip(text: String, limit: Option<usize>) -> String {
    match limit.and_then(|limit| text.char_indices().nth(limit)) {
        Some((index, _)) => text[..index].to_string(),
        None => text,
    }
}

fn two(value: u64) -> String {
    format!("{value:02}")
}

fn date(rng: &mut Rng) -> String {
    format!(
        "{}-{}-{}",
        2024 + rng.below(3),
        two(1 + rng.below(12)),
        two(1 + rng.below(28))
    )
}

fn timestamp(rng: &mut Rng) -> String {
    format!(
        "{} {}:{}:{}",
        date(rng),
        two(rng.below(24)),
        two(rng.below(60)),
        two(rng.below(60))
    )
}

fn uuid(rng: &mut Rng) -> String {
    let (high, low) = (rng.next(), rng.next());
    format!(
        "{:08x}-{:04x}-4{:03x}-{:04x}-{:012x}",
        high >> 32,
        (high >> 16) & 0xffff,
        high & 0xfff,
        0x8000 | (low >> 48) & 0x3fff,
        low & 0xffff_ffff_ffff
    )
}

fn words(rng: &mut Rng, count: u64) -> String {
    (0..count)
        .map(|_| rng.pick(&WORDS))
        .collect::<Vec<_>>()
        .join(" ")
}

fn text_for(name: &str, row: usize, unique: bool, rng: &mut Rng) -> String {
    let lower = name.to_ascii_lowercase();
    let has = |needle: &str| lower.contains(needle);
    let tag = if unique {
        row.to_string()
    } else {
        String::new()
    };
    if has("email") || has("mail") {
        let first = rng.pick(&FIRST).to_ascii_lowercase();
        format!("{first}.{}{row}@example.com", rng.pick(&WORDS))
    } else if has("first") && has("name") {
        format!("{}{tag}", rng.pick(&FIRST))
    } else if has("last") && has("name") || has("surname") {
        format!("{}{tag}", rng.pick(&LAST))
    } else if has("user") && has("name") || has("login") || has("handle") || has("slug") {
        format!("{}_{}{row}", rng.pick(&WORDS), rng.pick(&WORDS))
    } else if has("name") && (has("company") || has("org") || has("product") || has("item")) {
        format!("{} {}{tag}", rng.pick(&WORDS), rng.pick(&WORDS))
    } else if has("name") || has("author") || has("owner") {
        format!("{} {}{tag}", rng.pick(&FIRST), rng.pick(&LAST))
    } else if has("phone") || has("mobile") || has("tel") {
        format!("+1 555 {:03} {:04}", rng.below(1000), rng.below(10_000))
    } else if has("city") || has("town") {
        rng.pick(&CITIES).to_string()
    } else if has("country") {
        rng.pick(&COUNTRIES).to_string()
    } else if has("zip") || has("postal") {
        format!("{:05}", rng.below(100_000))
    } else if has("address") || has("street") {
        format!("{} {} St", 1 + rng.below(999), rng.pick(&WORDS))
    } else if has("url") || has("website") || has("link") {
        format!("https://example.com/{}/{row}", rng.pick(&WORDS))
    } else if has("status") || has("state") {
        rng.pick(&STATUSES).to_string()
    } else if has("color") || has("colour") {
        rng.pick(&COLORS).to_string()
    } else if has("currency") {
        rng.pick(&["USD", "EUR", "CLP", "JPY", "BRL"]).to_string()
    } else if has("lang") || has("locale") {
        rng.pick(&["en", "es", "pt", "ja", "ru"]).to_string()
    } else if has("code") || has("sku") || has("ref") || has("token") || has("key") {
        format!("{}-{:06}", rng.pick(&WORDS).to_ascii_uppercase(), row)
    } else if has("desc") || has("note") || has("comment") || has("body") || has("content") {
        let count = 6 + rng.below(8);
        words(rng, count)
    } else {
        format!(
            "{}{}",
            words(rng, 2),
            if unique { format!(" {row}") } else { tag }
        )
    }
}

fn number_for(name: &str, ty: ColumnType, row: usize, unique: bool, rng: &mut Rng) -> Value {
    let lower = name.to_ascii_lowercase();
    let has = |needle: &str| lower.contains(needle);
    if unique {
        return Value::Int(row as i64);
    }
    if ty == ColumnType::Decimal {
        let top = if has("price") || has("amount") || has("total") || has("cost") {
            500.
        } else if has("rate") || has("ratio") || has("percent") {
            1.
        } else if has("lat") {
            return Value::Float(((rng.unit() * 180. - 90.) * 1e5).round() / 1e5);
        } else if has("lon") || has("lng") {
            return Value::Float(((rng.unit() * 360. - 180.) * 1e5).round() / 1e5);
        } else {
            1000.
        };
        return Value::Float((rng.unit() * top * 100.).round() / 100.);
    }
    let top = if has("age") {
        return Value::Int(18 + rng.below(60) as i64);
    } else if has("year") {
        return Value::Int(2015 + rng.below(12) as i64);
    } else if has("qty") || has("quantity") || has("count") || has("stock") {
        100
    } else if has("rating") || has("score") || has("level") {
        return Value::Int(1 + rng.below(5) as i64);
    } else {
        1000
    };
    Value::Int(rng.below(top) as i64)
}

pub fn is_generated(column: &ColumnDefinition) -> bool {
    let default = column
        .default
        .as_deref()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let ty = column.data_type.to_ascii_lowercase();
    default.contains("nextval(")
        || default.contains("identity")
        || default.contains("auto_increment")
        || default.contains("unique_rowid")
        || ty.contains("serial")
        || ty.contains("identity")
}

pub struct GeneratedRows {
    columns: Vec<Column>,
    rows: Vec<Vec<Value>>,
}

impl ResultSet for GeneratedRows {
    fn columns(&self) -> &[Column] {
        &self.columns
    }

    fn row_count(&self) -> usize {
        self.rows.len()
    }

    fn value(&self, row: usize, column: usize) -> Value {
        self.rows[row][column].clone()
    }

    fn elapsed(&self) -> Duration {
        Duration::ZERO
    }

    fn statement(&self) -> &str {
        ""
    }
}

pub struct GenerateSpec<'a> {
    pub columns: &'a [ColumnDefinition],
    pub count: usize,
    pub first_key: i64,
    pub references: &'a HashMap<String, Vec<Value>>,
    pub seed: u64,
}

pub fn generate_rows(spec: &GenerateSpec) -> Result<GeneratedRows, String> {
    let count = spec.count.min(MAX_ROWS);
    let mut rng = Rng::new(spec.seed);
    let wanted: Vec<&ColumnDefinition> = spec
        .columns
        .iter()
        .filter(|column| !is_generated(column))
        .collect();
    if wanted.is_empty() {
        return Err(String::from("This table has no columns to fill."));
    }
    for column in &wanted {
        if column.foreign_key.is_some()
            && !column.nullable
            && spec
                .references
                .get(column.name.as_ref())
                .is_none_or(Vec::is_empty)
        {
            let target = column.foreign_key.as_ref().map(|key| key.table.to_string());
            return Err(format!(
                "{} points to {}, which has no rows yet. Fill that table first.",
                column.name,
                target.unwrap_or_default()
            ));
        }
    }
    let mut rows = Vec::with_capacity(count);
    for index in 0..count {
        let number = spec.first_key + index as i64;
        let row = wanted
            .iter()
            .map(|column| {
                let ty = column_type(&column.data_type);
                let numeric = ty.is_numeric();
                if column.foreign_key.is_some() {
                    return match spec.references.get(column.name.as_ref()) {
                        Some(values) if !values.is_empty() => {
                            values[rng.below(values.len() as u64) as usize].clone()
                        }
                        _ => Value::Null,
                    };
                }
                if column.primary_key && numeric {
                    return Value::Int(number);
                }
                let unique = column.unique || column.primary_key;
                if column.nullable && !unique && rng.below(12) == 0 {
                    return Value::Null;
                }
                let serial = usize::try_from(number).unwrap_or(index);
                match ty {
                    ColumnType::Integer | ColumnType::BigInt | ColumnType::Decimal => {
                        number_for(&column.name, ty, serial, unique, &mut rng)
                    }
                    ColumnType::Boolean => Value::Bool(rng.below(2) == 0),
                    ColumnType::Uuid => Value::Text(uuid(&mut rng).into()),
                    ColumnType::Json => Value::Text(
                        format!(
                            "{{\"tag\": \"{}\", \"value\": {}}}",
                            rng.pick(&WORDS),
                            rng.below(100)
                        )
                        .into(),
                    ),
                    ColumnType::Timestamp => {
                        let lower = column.data_type.to_ascii_lowercase();
                        let text = if lower.contains("time") && lower.contains("stamp")
                            || lower.contains("datetime")
                        {
                            timestamp(&mut rng)
                        } else if lower.starts_with("time") {
                            format!(
                                "{}:{}:{}",
                                two(rng.below(24)),
                                two(rng.below(60)),
                                two(rng.below(60))
                            )
                        } else {
                            date(&mut rng)
                        };
                        Value::Text(text.into())
                    }
                    ColumnType::Text | ColumnType::Enum => Value::Text(
                        clip(
                            text_for(&column.name, serial, unique, &mut rng),
                            length_limit(&column.data_type),
                        )
                        .into(),
                    ),
                }
            })
            .collect();
        rows.push(row);
    }
    Ok(GeneratedRows {
        columns: wanted
            .iter()
            .map(|column| Column::new(&column.name, column_type(&column.data_type)))
            .collect(),
        rows,
    })
}

pub fn generate_sql(
    driver: DriverKind,
    schema: &str,
    table: &str,
    spec: &GenerateSpec,
) -> Result<String, String> {
    let rows = generate_rows(spec)?;
    Ok(insert_statements(driver, schema, table, &rows, BATCH).join("\n\n"))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use domain::ForeignKeyRef;

    use super::*;

    fn column(name: &str, data_type: &str) -> ColumnDefinition {
        ColumnDefinition {
            position: 0,
            name: Arc::from(name),
            data_type: Arc::from(data_type),
            nullable: false,
            default: None,
            primary_key: false,
            unique: false,
            foreign_key: None,
            comment: None,
        }
    }

    fn users() -> Vec<ColumnDefinition> {
        let mut id = column("id", "integer");
        id.primary_key = true;
        let mut email = column("email", "varchar(24)");
        email.unique = true;
        let mut team = column("team_id", "integer");
        team.foreign_key = Some(ForeignKeyRef {
            table: Arc::from("teams"),
            column: Arc::from("id"),
        });
        let mut serial = column("seq", "bigint");
        serial.default = Some(Arc::from("nextval('users_seq'::regclass)"));
        vec![
            id,
            email,
            column("full_name", "text"),
            column("age", "integer"),
            column("price", "numeric(10,2)"),
            column("created_at", "timestamp without time zone"),
            column("birthday", "date"),
            column("active", "boolean"),
            column("token", "uuid"),
            team,
            serial,
        ]
    }

    #[test]
    fn rows_fit_their_columns_and_repeat_for_the_same_seed() {
        let columns = users();
        let references =
            HashMap::from([(String::from("team_id"), vec![Value::Int(7), Value::Int(9)])]);
        let spec = GenerateSpec {
            columns: &columns,
            count: 40,
            first_key: 101,
            references: &references,
            seed: 42,
        };
        let rows = generate_rows(&spec).unwrap();
        assert_eq!(rows.row_count(), 40);
        assert_eq!(rows.columns().len(), 10);
        assert!(rows.columns().iter().all(|column| &*column.name != "seq"));
        let mut emails = std::collections::HashSet::new();
        for row in 0..40 {
            assert_eq!(rows.value(row, 0), Value::Int(101 + row as i64));
            let Value::Text(email) = rows.value(row, 1) else {
                panic!("email is text");
            };
            assert!(email.chars().count() <= 24, "{email}");
            assert!(emails.insert(email.to_string()));
            assert!(matches!(rows.value(row, 3), Value::Int(age) if (18..78).contains(&age)));
            assert!(
                matches!(rows.value(row, 4), Value::Float(price) if (0. ..=500.).contains(&price))
            );
            let Value::Text(created) = rows.value(row, 5) else {
                panic!("timestamp is text");
            };
            assert_eq!(created.len(), 19, "{created}");
            let Value::Text(birthday) = rows.value(row, 6) else {
                panic!("date is text");
            };
            assert_eq!(birthday.len(), 10);
            let Value::Text(token) = rows.value(row, 8) else {
                panic!("uuid is text");
            };
            assert_eq!(token.len(), 36);
            assert!(matches!(rows.value(row, 9), Value::Int(7 | 9)));
        }
        let again = generate_rows(&spec).unwrap();
        assert_eq!(again.rows, rows.rows);
        let sql = generate_sql(DriverKind::Postgres, "public", "users", &spec).unwrap();
        assert!(sql.starts_with("INSERT INTO \"public\".\"users\" (\"id\", \"email\""));
        assert!(!sql.contains("\"seq\""));
    }

    #[test]
    fn required_references_need_rows_and_text_is_escaped() {
        let columns = users();
        let empty = HashMap::new();
        let error = generate_rows(&GenerateSpec {
            columns: &columns,
            count: 5,
            first_key: 1,
            references: &empty,
            seed: 1,
        });
        assert!(error.is_err_and(|message| message.contains("teams")));
        let notes = vec![column("note", "text")];
        let sql = generate_sql(
            DriverKind::MySql,
            "",
            "it's",
            &GenerateSpec {
                columns: &notes,
                count: 3,
                first_key: 1,
                references: &empty,
                seed: 3,
            },
        )
        .unwrap();
        assert!(sql.starts_with("INSERT INTO `it's` (`note`) VALUES"));
        assert_eq!(length_limit("character varying(30)"), Some(30));
        assert_eq!(length_limit("numeric(10,2)"), None);
        let only_serial = vec![{
            let mut id = column("id", "serial");
            id.primary_key = true;
            id
        }];
        assert!(
            generate_rows(&GenerateSpec {
                columns: &only_serial,
                count: 1,
                first_key: 1,
                references: &empty,
                seed: 1,
            })
            .is_err()
        );
    }
}
