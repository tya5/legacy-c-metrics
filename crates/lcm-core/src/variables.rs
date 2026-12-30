//! `lcm variables` の出力（ADR-086）。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{GroupLevel, Incompatibility};

/// ファイルスコープの変数を、減らすのに要る作業で分けた結果。封筒の`result`。分類は候補であり、
/// 変えて安全であることの証明ではない。アセンブリ、リンカスクリプト、解析していない構成からの使用は
/// 見えない。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Variables {
    /// 調べたスナップショットのID。
    pub snapshot_id: i64,
    /// `--base`のスナップショットのID。なければnull。
    pub base_snapshot_id: Option<i64>,
    /// 互換でない点。`--allow-incompatible`で実行したときだけ空でなくなる。
    pub incompatibilities: Vec<Incompatibility>,
    /// 解析した構成のID。分類はこの構成の中だけのもの。
    pub build_profile_ids: Vec<String>,
    /// 変数一つずつ。書くファイル、参照のあるファイル、関数の数の多い順、次にパスと名前。
    /// `--kind`があれば、その分類のものだけ。
    pub rows: Vec<VariableRow>,
    /// 分類ごとの数。全体、次にモジュールごと（`--config`に`[[modules]]`があるとき）。どちらの
    /// スナップショットでも0のものは出さない。
    pub counts: Vec<VariableCount>,
    /// 参照のあるファイルの集合が同じ変数の組。直す作業のない`constant`と`file_private`の変数は
    /// 入れない。変数の数の多い順、次にファイル。
    pub groups: Vec<VariableGroup>,
    /// 定義の見つからない構成が一つでもある（`external`の参照がある）変数の名前の数。その構成の
    /// 参照は、ほかの構成に定義があっても`rows`に入っていない。
    pub external_names: u64,
    /// `--base`にあって、なくなった変数。パスと名前の順。`--base`がなければnull。
    pub removed: Option<Vec<RemovedVariable>>,
    /// 行の`isr_shared`がnullになり得る理由。構成ごとに1回だけ出す（その構成のほとんどの行に
    /// 同じように効くため）。構成ID、理由、パス、関数の順。
    pub isr_limits: Vec<IsrLimit>,
}

/// 一つの構成で`isr_shared`を決められない理由と、当たるもの一つ。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, JsonSchema)]
pub struct IsrLimit {
    pub build_profile_id: String,
    pub reason: IsrLimitReason,
    /// 当たるもののあるファイル。`no_interrupt_handler`ではnull。
    pub path: Option<String>,
    /// `indirect_call`・`ambiguous_call`の関数のID。ほかの理由ではnull。
    pub entity_id: Option<String>,
    /// `indirect_call`・`ambiguous_call`の関数の名前。ほかの理由と、名前が決まらない関数ではnull。
    pub symbol: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IsrLimitReason {
    /// この構成には割り込みハンドラが見つからない。判定にこの構成は使わない。
    NoInterruptHandler,
    /// 割り込みの側の関数`symbol`に、呼び先の分からない呼び出し（関数ポインタ）がある。
    IndirectCall,
    /// 割り込みの側の関数`symbol`に、定義が2つ以上あって呼び先の決まらない呼び出しがある。
    AmbiguousCall,
    /// ファイル`path`に、ハンドラかどうかが決まらない関数があり得る。
    UndecidedHandler,
    /// 翻訳単位`path`の解析が完全でない。使えないデータベースのエントリ（ADR-091）では、
    /// `path`はデータベースの`file`の文字列。
    IncompleteTranslationUnit,
}

/// 変数一つ。参照は、定義のファイルをコンパイルしたすべての構成の和。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct VariableRow {
    /// 定義のあるファイル（ルート相対パス）。
    pub path: String,
    pub line: u32,
    /// 変数のID。
    pub entity_id: String,
    pub symbol: String,
    /// `path`のモジュール（`--config`の`[[modules]]`）。なければnull。
    pub module: Option<String>,
    pub kind: VariableKind,
    /// `undetermined`と`writer_unknown`の、当たった理由すべて。ほかの`kind`では空。
    pub reasons: Vec<VariableReason>,
    /// 内部リンケージか。構成か翻訳単位で違うか、解析に失敗した構成があればnull。
    pub internal_linkage: Option<bool>,
    /// どれかの構成で`volatile`か。翻訳単位で違うか解析に失敗した構成があり、決まらなければnull。
    pub volatile: Option<bool>,
    /// `const`でなく、割り込みハンドラからたどり着く関数と、そうでない側の関数の両方からの参照が
    /// 見つかったか。決まらなければnull。見えない呼び出しがあり得るので、共有の証明ではない。
    pub isr_shared: Option<bool>,
    /// ADR-095: 変数の名前を作るマクロ（いちばん外側の展開のもの）。構成の順で最初のもの。
    /// どの構成でもマクロが作らなければnull。
    #[serde(rename = "macro")]
    pub macro_name: Option<String>,
    /// 組のID（`groups`）。参照がないか、`constant`・`file_private`ならnull。
    pub group: Option<String>,
    /// 名前で書く参照のあるファイル。
    pub writer_files: Vec<String>,
    /// 参照のあるファイル（初期化子を含む）。
    pub files: Vec<String>,
    /// ADR-105: 変数の、定義でない`extern`宣言が書かれたファイル（関数の中の宣言を含む）。どの
    /// 変数のものか決まらない宣言が、ほかのファイルにあればnull。内部リンケージの変数では空。
    /// 解析していないファイルの宣言は出ない。`kind`には使わない。
    pub declared_files: Option<Vec<String>>,
    /// 解析したどの構成でもコンパイラが見なかった所に、変数の名前が書かれたファイル。名前の一致で
    /// あり、使用とは限らないので、`kind`には使わない。解析していないファイルは出ない。
    pub uncompiled_files: Vec<String>,
    /// 参照する異なる関数の数。
    pub function_count: u64,
    /// `--base`との違い。`--base`がなければnull。
    pub status: Option<VariableStatus>,
    /// `changed`のとき、baseでの分類。それ以外はnull。
    pub base_kind: Option<VariableKind>,
}

/// 変数を減らすのに要る作業の種類。上から見て最初に当たったもの一つ。
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum VariableKind {
    /// すべての構成で`const`。書き換わらない。
    Constant,
    /// 書くファイルが2つ以上。持ち主を決める設計の見直し。
    MultipleWriterFiles,
    /// `reasons`のために決まらない。
    Undetermined,
    /// 参照がない。消す候補。
    Unreferenced,
    /// 書く参照と`address`がなく、`volatile`でない。`const`を付ける候補。
    NeverWritten,
    /// 参照がすべて`write`で、`volatile`でない。書き込みごと消す候補。
    NeverRead,
    /// 参照がすべて同じ一つの関数にある。関数の中へ移す候補。
    SingleFunction,
    /// すべての構成で内部リンケージ。すでにファイルに閉じている。
    FilePrivate,
    /// 参照が一つのファイルだけ。そのファイルへ移して`static`にする候補。
    SingleFile,
    /// 書くファイルが一つで、`address`がない。読む側を関数経由にする候補。
    SingleWriterFile,
    /// 誰が書くか決まらない（`reasons`）。人が確かめる。
    WriterUnknown,
}

/// 分類が決まらない理由。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VariableReason {
    /// 解析が完全でない翻訳単位があり、参照か性質を見落とし得る。
    IncompleteSymbolReferences,
    /// その名前の定義が2つ以上あり、参照先が決まらない参照がある。
    AmbiguousDefinition,
    /// 属性`used`・`retain`・`weak`のどれかがあり、名前の参照がなくても外から使われ得る。
    Kept,
    /// 翻訳単位ごとに別の実体になる。
    Copied,
    /// 変数の性質のどれかが、ヘッダーを読む翻訳単位で違う。
    TranslationUnitDependent,
    /// `writer_unknown`: アドレスを取る参照がある。渡した先が書き得る。
    Address,
    /// `writer_unknown`: 名前で書く所のない`volatile`。ハードウェアなどが書き得る。
    VolatileWithoutWrite,
}

/// `--base`との違い。変数は（パス、名前）で対応させる。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VariableStatus {
    New,
    /// `kind`が違う。
    Changed,
    Existing,
}

/// 全体か一つのモジュールの、一つの分類の数。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct VariableCount {
    /// `repository`（全体）か`module`。
    pub level: GroupLevel,
    /// モジュールのID。`repository`と、どのモジュールにも属さない変数ではnull。
    pub module: Option<String>,
    pub kind: VariableKind,
    pub variables: u64,
    /// そのうち`isr_shared`がtrueのもの。
    pub isr_shared: u64,
    /// `--base`での`variables`と`isr_shared`。`--base`がなければnull。
    pub base_variables: Option<u64>,
    pub base_isr_shared: Option<u64>,
}

/// 参照のあるファイルの集合が同じ変数の組。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct VariableGroup {
    /// `files`の圧縮JSON配列のSHA-256の先頭12桁。
    pub id: String,
    /// パスの順。
    pub files: Vec<String>,
    pub variables: u64,
    /// 分類ごとの数。0のものは出さない。
    pub kinds: Vec<VariableGroupKind>,
    /// 組の変数。パスと名前の順。
    pub members: Vec<VariableGroupMember>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct VariableGroupMember {
    pub path: String,
    pub symbol: String,
    pub kind: VariableKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct VariableGroupKind {
    pub kind: VariableKind,
    pub variables: u64,
}

/// `--base`にだけある変数。値はbaseのもの。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct RemovedVariable {
    pub path: String,
    pub entity_id: String,
    pub symbol: String,
    pub module: Option<String>,
    pub kind: VariableKind,
}
