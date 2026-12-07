use domain::ColumnType;

use crate::params::Backend;

pub(crate) fn base_name(type_name: &str) -> String {
    let upper = type_name.trim().to_ascii_uppercase();
    let base = upper.split('(').next().unwrap_or(&upper).trim();
    base.strip_prefix("PG_CATALOG.").unwrap_or(base).to_owned()
}

pub(crate) fn column_type(backend: Backend, type_name: &str) -> ColumnType {
    let base = base_name(type_name);
    if base.ends_with("[]") || base.starts_with('_') {
        return ColumnType::Text;
    }
    let unsigned = base.contains("UNSIGNED");
    let word = base.split_whitespace().next().unwrap_or("");
    match word {
        "BOOL" | "BOOLEAN" => ColumnType::Boolean,
        "INT8" | "BIGINT" | "BIGSERIAL" | "SERIAL8" | "OID" => ColumnType::BigInt,
        "INTEGER" if backend == Backend::Sqlite => ColumnType::BigInt,
        "INT" | "INTEGER" | "INT4" | "MEDIUMINT" | "SERIAL" | "SERIAL4" if unsigned => {
            ColumnType::BigInt
        }
        "INT" | "INTEGER" | "INT4" | "INT2" | "SMALLINT" | "TINYINT" | "MEDIUMINT" | "SERIAL"
        | "SERIAL4" | "SMALLSERIAL" | "YEAR" => ColumnType::Integer,
        "NUMERIC" | "DECIMAL" | "DEC" | "FIXED" | "FLOAT" | "FLOAT4" | "FLOAT8" | "DOUBLE"
        | "REAL" | "MONEY" => ColumnType::Decimal,
        "UUID" => ColumnType::Uuid,
        "JSON" | "JSONB" => ColumnType::Json,
        "DATE" | "TIME" | "TIMETZ" | "TIMESTAMP" | "TIMESTAMPTZ" | "DATETIME" | "INTERVAL" => {
            ColumnType::Timestamp
        }
        "ENUM" | "SET" if backend == Backend::MySql => ColumnType::Enum,
        _ => ColumnType::Text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn postgres_types_map_to_domain_types() {
        let cases = [
            ("INT4", ColumnType::Integer),
            ("INT2", ColumnType::Integer),
            ("INT8", ColumnType::BigInt),
            ("NUMERIC", ColumnType::Decimal),
            ("FLOAT8", ColumnType::Decimal),
            ("TEXT", ColumnType::Text),
            ("UUID", ColumnType::Uuid),
            ("BOOL", ColumnType::Boolean),
            ("TIMESTAMPTZ", ColumnType::Timestamp),
            ("JSONB", ColumnType::Json),
            ("INT4[]", ColumnType::Text),
            ("plan_tier", ColumnType::Text),
        ];
        for (name, expected) in cases {
            assert_eq!(column_type(Backend::Postgres, name), expected, "{name}");
        }
    }

    #[test]
    fn mysql_types_map_to_domain_types() {
        let cases = [
            ("INT", ColumnType::Integer),
            ("INT UNSIGNED", ColumnType::BigInt),
            ("BIGINT UNSIGNED", ColumnType::BigInt),
            ("TINYINT", ColumnType::Integer),
            ("BOOLEAN", ColumnType::Boolean),
            ("DECIMAL", ColumnType::Decimal),
            ("DOUBLE", ColumnType::Decimal),
            ("DATETIME", ColumnType::Timestamp),
            ("ENUM", ColumnType::Enum),
            ("VARCHAR", ColumnType::Text),
            ("JSON", ColumnType::Json),
        ];
        for (name, expected) in cases {
            assert_eq!(column_type(Backend::MySql, name), expected, "{name}");
        }
    }

    #[test]
    fn sqlite_integers_are_64_bit() {
        assert_eq!(column_type(Backend::Sqlite, "INTEGER"), ColumnType::BigInt);
        assert_eq!(
            column_type(Backend::Sqlite, "varchar(20)"),
            ColumnType::Text
        );
        assert_eq!(column_type(Backend::Sqlite, "BOOLEAN"), ColumnType::Boolean);
        assert_eq!(column_type(Backend::Sqlite, "ENUM"), ColumnType::Text);
    }
}
