//! Generic-plan `EXPLAIN (ANALYZE, BUFFERS)` runner for store hot-path tests.

use std::fmt::Write as _;

use sqlx::AssertSqlSafe;

use super::{Param, Scope, Sql};
use crate::error::StoreError;

impl Scope<'_> {
    /// Runs `sql` through `PREPARE` + `EXPLAIN (ANALYZE, BUFFERS) EXECUTE` under
    /// `SET LOCAL plan_cache_mode = force_generic_plan`, returning the PostgreSQL plan
    /// lines produced for a real generic cached plan (matching sqlx prepared statements).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::TimeOutOfRange`] if a bound time is invalid, or
    /// [`StoreError::Database`] if PostgreSQL rejects the statement.
    pub(crate) async fn explain_generic_plan(
        &mut self,
        sql: Sql,
    ) -> Result<Vec<String>, StoreError> {
        if let Some(millis) = sql.invalid_time {
            return Err(StoreError::TimeOutOfRange(millis));
        }
        let (types, literals) = format_params(&sql.params);
        let prepare = if types.is_empty() {
            format!("PREPARE hotpath_plan AS {}", sql.text)
        } else {
            format!("PREPARE hotpath_plan ({types}) AS {}", sql.text)
        };
        let execute = if literals.is_empty() {
            "EXPLAIN (ANALYZE, BUFFERS) EXECUTE hotpath_plan".to_owned()
        } else {
            format!("EXPLAIN (ANALYZE, BUFFERS) EXECUTE hotpath_plan ({literals})")
        };
        sqlx::query("SET LOCAL plan_cache_mode = force_generic_plan")
            .persistent(false)
            .execute(&mut *self.conn)
            .await?;
        sqlx::query(AssertSqlSafe(prepare))
            .persistent(false)
            .execute(&mut *self.conn)
            .await?;
        let plan: Result<Vec<String>, sqlx::Error> = sqlx::query_scalar(AssertSqlSafe(execute))
            .persistent(false)
            .fetch_all(&mut *self.conn)
            .await;
        if let Err(error) = sqlx::query("DEALLOCATE hotpath_plan")
            .persistent(false)
            .execute(&mut *self.conn)
            .await
        {
            tracing::debug!(%error, "deallocating hotpath_plan after generic EXPLAIN");
        }
        Ok(plan?)
    }
}

fn format_params(params: &[Param]) -> (String, String) {
    let mut types = String::new();
    let mut literals = String::new();
    for (idx, param) in params.iter().enumerate() {
        if idx > 0 {
            types.push_str(", ");
            literals.push_str(", ");
        }
        let (pg_type, literal) = param_type_and_literal(param);
        types.push_str(pg_type);
        literals.push_str(&literal);
    }
    (types, literals)
}

fn quote_text(value: &str) -> String {
    let escaped = value.replace('\'', "''");
    format!("'{escaped}'")
}

fn param_type_and_literal(param: &Param) -> (&'static str, String) {
    match param {
        Param::Text(v) | Param::OptText(Some(v)) => ("text", quote_text(v)),
        Param::SmallInt(v) => ("smallint", format!("{v}::smallint")),
        Param::Int32(v) | Param::OptInt32(Some(v)) => ("integer", format!("{v}::integer")),
        Param::Int(v) | Param::OptInt(Some(v)) => ("bigint", format!("{v}::bigint")),
        Param::Float(v) | Param::OptFloat(Some(v)) => {
            ("double precision", format!("{v}::double precision"))
        }
        Param::Bool(v) | Param::OptBool(Some(v)) => {
            ("boolean", if *v { "true" } else { "false" }.to_owned())
        }
        Param::Jsonb(v) | Param::OptJsonb(Some(v)) => {
            ("jsonb", format!("{}::jsonb", quote_text(v)))
        }
        Param::Id(Some(u)) => ("uuid", format!("'{u}'::uuid")),
        Param::Id(None) => ("uuid", "NULL::uuid".to_owned()),
        Param::OptJsonb(None) => ("jsonb", "NULL::jsonb".to_owned()),
        Param::OptFloat(None) => ("double precision", "NULL::double precision".to_owned()),
        Param::OptInt32(None) => ("integer", "NULL::integer".to_owned()),
        Param::OptInt(None) => ("bigint", "NULL::bigint".to_owned()),
        Param::OptBool(None) => ("boolean", "NULL::boolean".to_owned()),
        Param::OptText(None) => ("text", "NULL::text".to_owned()),
        Param::OptTexts(Some(vs)) => {
            let mut out = String::from("ARRAY[");
            for (i, v) in vs.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                out.push_str(&quote_text(v));
            }
            out.push_str("]::text[]");
            ("text[]", out)
        }
        Param::OptTexts(None) => ("text[]", "NULL::text[]".to_owned()),
        Param::Bytes(bs) => {
            let mut hex = String::with_capacity(bs.len() * 2 + 12);
            hex.push_str("'\\x");
            for b in bs {
                let _ = write!(hex, "{b:02x}");
            }
            hex.push_str("'::bytea");
            ("bytea", hex)
        }
        Param::Date(day) => ("date", format!("DATE '{day}'")),
        Param::Time(ms) | Param::OptTime(Some(ms)) => {
            ("timestamptz", crate::testing::time_sql(*ms))
        }
        Param::TimeMicros(us) => (
            "timestamptz",
            format!("(TIMESTAMPTZ 'epoch' + {us} * INTERVAL '1 microsecond')"),
        ),
        Param::OptTime(None) => ("timestamptz", "NULL::timestamptz".to_owned()),
        Param::Ids(ids) => {
            let mut out = String::from("ARRAY[");
            for (i, u) in ids.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                let _ = write!(out, "'{u}'::uuid");
            }
            out.push_str("]::uuid[]");
            ("uuid[]", out)
        }
        Param::Ints(ints) => {
            let mut out = String::from("ARRAY[");
            for (i, n) in ints.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                let _ = write!(out, "{n}::bigint");
            }
            out.push_str("]::bigint[]");
            ("bigint[]", out)
        }
    }
}
