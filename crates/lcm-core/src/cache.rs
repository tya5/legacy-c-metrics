//! キャッシュ（ADR-009、ADR-056）の出力の型。

use schemars::JsonSchema;
use serde::Serialize;

/// キャッシュの使われ方（ADR-056）。stageごとの件数。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
pub struct CacheReport {
    /// `source`: ファイル単位のS/Pの結果（構成を使わないエンジン呼び出し）。
    pub source: StageReport,
}

/// 1つのstageの翻訳単位の件数。`reused + reanalyzed`がそのstageのエンジン呼び出しの数。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub struct StageReport {
    /// 解析し直した理由ごとの件数。
    pub misses: MissCounts,
    /// エンジンで解析し直した件数（`misses`の合計と同じ）。
    pub reanalyzed: u64,
    /// キャッシュの結果を使った件数。
    pub reused: u64,
}

/// 解析し直した理由（ADR-056）。`cache_corrupt`と`cache_stale`はキャッシュ運用の事情で、解析診断ではない。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub struct MissCounts {
    /// 結果のファイルが壊れていた、または読めなかった。
    pub cache_corrupt: u64,
    /// 別のエンジン・式・スキーマの版で作った結果しかなかった。
    pub cache_stale: u64,
    /// キャッシュにその入力の結果がない。
    pub not_found: u64,
}

/// `lcm cache`の`result`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum CacheCommandResult {
    /// 使っているキャッシュの量。
    Info {
        /// キャッシュのディレクトリの下の、このツールが使う配置の版のディレクトリ（`<cache-dir>/v1`）。
        directory: String,
        entries: u64,
        /// エントリの大きさの合計（2つのエントリが共有するartifactは2回数える）。
        bytes: u64,
        /// 上限（`--cache-max-size`、既定2 GiB）。
        max_size: u64,
    },
    /// 全エントリのartifactを調べた結果。何も変更しない。
    Verify {
        /// キャッシュのディレクトリの下の、このツールが使う配置の版のディレクトリ（`<cache-dir>/v1`）。
        directory: String,
        entries: u64,
        /// artifactがない、または内容がそのハッシュと違うエントリ。次に読まれたときミスとして消える。
        corrupt: u64,
        /// どのエントリも指さないartifactのファイル。
        orphans: u64,
    },
    /// 全エントリとartifactを消した結果。スナップショットには影響しない。
    Clean {
        /// キャッシュのディレクトリの下の、このツールが使う配置の版のディレクトリ（`<cache-dir>/v1`）。
        directory: String,
        removed_entries: u64,
        removed_bytes: u64,
    },
}
