//! What a runtime keeps on its own disk: where it belongs, the bundles it was given, and the
//! readings that have not reached the control plane yet. SQLite, so a runtime needs no database
//! server and survives a restart with everything it was holding.

use edge_protocol::{Reading, SignedBundle};
use serde_json::Value;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::{Row, SqlitePool};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("the runtime's store failed: {0}")]
    Database(#[from] sqlx::Error),
    #[error("something in the store cannot be read")]
    Unreadable,
}

#[derive(Clone)]
pub struct Store {
    pool: SqlitePool,
}

const SCHEMA: &[&str] = &[
    "CREATE TABLE IF NOT EXISTS state (
       key   TEXT PRIMARY KEY,
       value TEXT NOT NULL
     )",
    // `status`: active is what runs; previous is the one before it, kept for a way back.
    "CREATE TABLE IF NOT EXISTS bundles (
       sequence  INTEGER PRIMARY KEY,
       payload   TEXT NOT NULL,
       signature TEXT NOT NULL,
       key_id    TEXT NOT NULL,
       status    TEXT NOT NULL CHECK (status IN ('active', 'previous', 'retired'))
     )",
    "CREATE TABLE IF NOT EXISTS buffer (
       seq         INTEGER PRIMARY KEY AUTOINCREMENT,
       key         TEXT NOT NULL UNIQUE,
       data_point  TEXT NOT NULL,
       occurred_at TEXT NOT NULL,
       value       TEXT NOT NULL
     )",
];

impl Store {
    /// Opens the store at `path`, making it if it is not there. `":memory:"` is for tests that
    /// need one connection and no file.
    pub async fn open(path: &str) -> Result<Store, StoreError> {
        let options = if path == ":memory:" {
            SqliteConnectOptions::new().in_memory(true)
        } else {
            SqliteConnectOptions::new()
                .filename(path)
                .create_if_missing(true)
        };
        let pool = SqlitePoolOptions::new()
            // One connection, so an in-memory store is one store and writes never collide.
            .max_connections(1)
            .connect_with(options)
            .await?;
        for statement in SCHEMA {
            sqlx::query(*statement).execute(&pool).await?;
        }
        Ok(Store { pool })
    }

    pub async fn get(&self, key: &str) -> Result<Option<String>, StoreError> {
        Ok(sqlx::query_scalar("SELECT value FROM state WHERE key = ?")
            .bind(key)
            .fetch_optional(&self.pool)
            .await?)
    }

    pub async fn set(&self, key: &str, value: &str) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT INTO state (key, value) VALUES (?, ?)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        )
        .bind(key)
        .bind(value)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Makes this bundle the one that runs. The one that ran becomes the previous one, and
    /// the one before that is let go.
    pub async fn activate(&self, bundle: &SignedBundle, sequence: i64) -> Result<(), StoreError> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("UPDATE bundles SET status = 'retired' WHERE status = 'previous'")
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE bundles SET status = 'previous' WHERE status = 'active'")
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "INSERT INTO bundles (sequence, payload, signature, key_id, status)
             VALUES (?, ?, ?, ?, 'active')
             ON CONFLICT (sequence) DO UPDATE SET payload = excluded.payload,
               signature = excluded.signature, key_id = excluded.key_id, status = 'active'",
        )
        .bind(sequence)
        .bind(&bundle.payload)
        .bind(&bundle.signature)
        .bind(&bundle.key_id)
        .execute(&mut *tx)
        .await?;
        sqlx::query("DELETE FROM bundles WHERE status = 'retired'")
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    async fn bundle_with(&self, status: &str) -> Result<Option<(i64, SignedBundle)>, StoreError> {
        let row = sqlx::query(
            "SELECT sequence, payload, signature, key_id FROM bundles WHERE status = ?",
        )
        .bind(status)
        .fetch_optional(&self.pool)
        .await?;
        row.map(|row| {
            Ok((
                row.try_get("sequence")?,
                SignedBundle {
                    payload: row.try_get("payload")?,
                    signature: row.try_get("signature")?,
                    key_id: row.try_get("key_id")?,
                },
            ))
        })
        .transpose()
    }

    pub async fn active_bundle(&self) -> Result<Option<(i64, SignedBundle)>, StoreError> {
        self.bundle_with("active").await
    }

    pub async fn previous_bundle(&self) -> Result<Option<(i64, SignedBundle)>, StoreError> {
        self.bundle_with("previous").await
    }

    /// Puts a reading in the buffer. When the buffer is over `cap`, the oldest readings are
    /// dropped and counted: a runtime that is cut off for long keeps the newest, and says how
    /// much it let go. A key already in the buffer is kept once.
    pub async fn push(&self, reading: &Reading, cap: usize) -> Result<u32, StoreError> {
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT OR IGNORE INTO buffer (key, data_point, occurred_at, value)
             VALUES (?, ?, ?, ?)",
        )
        .bind(&reading.key)
        .bind(&reading.data_point)
        .bind(&reading.occurred_at)
        .bind(reading.value.to_string())
        .execute(&mut *tx)
        .await?;
        let over: i64 = sqlx::query_scalar("SELECT MAX(COUNT(*) - ?, 0) FROM buffer")
            .bind(i64::try_from(cap).unwrap_or(i64::MAX))
            .fetch_one(&mut *tx)
            .await?;
        if over > 0 {
            sqlx::query(
                "DELETE FROM buffer WHERE seq IN (SELECT seq FROM buffer ORDER BY seq LIMIT ?)",
            )
            .bind(over)
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "INSERT INTO state (key, value) VALUES ('dropped', ?)
                 ON CONFLICT (key) DO UPDATE SET value = CAST(value AS INTEGER) + ?",
            )
            .bind(over.to_string())
            .bind(over)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(u32::try_from(over).unwrap_or(u32::MAX))
    }

    /// The oldest readings, up to `limit`, in the order they were made.
    pub async fn oldest(&self, limit: usize) -> Result<Vec<Reading>, StoreError> {
        let rows = sqlx::query(
            "SELECT key, data_point, occurred_at, value FROM buffer ORDER BY seq LIMIT ?",
        )
        .bind(i64::try_from(limit).unwrap_or(i64::MAX))
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|row| {
                let value: String = row.try_get("value")?;
                Ok(Reading {
                    key: row.try_get("key")?,
                    data_point: row.try_get("data_point")?,
                    occurred_at: row.try_get("occurred_at")?,
                    value: serde_json::from_str::<Value>(&value)
                        .map_err(|_| StoreError::Unreadable)?,
                })
            })
            .collect()
    }

    /// Lets go of readings the control plane has taken.
    pub async fn remove(&self, keys: &[String]) -> Result<(), StoreError> {
        let mut tx = self.pool.begin().await?;
        for key in keys {
            sqlx::query("DELETE FROM buffer WHERE key = ?")
                .bind(key)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Takes readings out that the control plane will never accept, and counts them with the
    /// ones dropped for want of room, so they are reported and not just gone.
    pub async fn discard(&self, keys: &[String]) -> Result<(), StoreError> {
        let mut tx = self.pool.begin().await?;
        let mut gone = 0i64;
        for key in keys {
            let done = sqlx::query("DELETE FROM buffer WHERE key = ?")
                .bind(key)
                .execute(&mut *tx)
                .await?;
            gone += i64::try_from(done.rows_affected()).unwrap_or(0);
        }
        if gone > 0 {
            sqlx::query(
                "INSERT INTO state (key, value) VALUES ('dropped', ?)
                 ON CONFLICT (key) DO UPDATE SET value = CAST(value AS INTEGER) + ?",
            )
            .bind(gone.to_string())
            .bind(gone)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn buffered(&self) -> Result<u32, StoreError> {
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM buffer")
            .fetch_one(&self.pool)
            .await?;
        Ok(u32::try_from(count).unwrap_or(u32::MAX))
    }

    /// How many readings were dropped for want of room, over the life of this store.
    pub async fn dropped(&self) -> Result<u32, StoreError> {
        let count = self.get("dropped").await?;
        Ok(count.and_then(|c| c.parse().ok()).unwrap_or(0))
    }
}
