//! `lcm impact` の出力（ADR-085、ADR-117、ADR-119）。

use schemars::JsonSchema;
use serde::Serialize;

use crate::VariableUsage;

/// 変数か関数一つの変更、または二つのスナップショットの間の変更の影響範囲。封筒の`result`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Impact {
    /// 調べたスナップショットのID。
    pub snapshot_id: i64,
    /// `--base`の、変更前のスナップショットのID。`--base`がなければnull（ADR-119）。
    pub base_snapshot_id: Option<i64>,
    /// `--base`で、変わった関数と変数。パス、行、`entity`、IDの順。`--base`がなければnull。
    pub changes: Option<Vec<ImpactChange>>,
    /// `--base`で、影響を求められない変更（関数の外に書かれた字句）。パス、`side`、行の順。空なら、
    /// 変わった字句のすべてが`changes`で説明できる。`--base`がなければnull。
    pub unfollowed: Option<Vec<ImpactUnfollowed>>,
    /// 構成ID・`relation`・変数・パス・関数の順。
    pub rows: Vec<ImpactRow>,
    /// `--callers`で呼び出し元をたどった関数（始まりを含む）。構成ごとに1件で、構成ID・`step`・
    /// パス・関数の順。`--callers`がなければnull（ADR-117）。
    pub callers: Option<Vec<ImpactCaller>>,
    /// 解析したどの構成でもコンパイラが見なかった所（通らないアーム、マクロが捨てた引数、構成の
    /// データベースにないファイルなど）に書かれた、指定した変数・関数の名前。パス、行の順。名前の
    /// 一致であり、使用とは限らないので、`rows`と`counts`には入れない。解析していないファイルの
    /// 中は、ここにも出ない。
    pub uncompiled: Vec<ImpactUncompiled>,
    /// 構成ごとの、行に現れるものの数。スナップショットの構成すべて（`--base`では、両方の
    /// スナップショットにある構成）。
    pub counts: Vec<ImpactCounts>,
    /// 構成ごとの、行に出ていないものがあり得る理由。空なら、解析した範囲では見落としの原因が
    /// 見つかっていない。
    pub limits: Vec<ImpactLimit>,
}

/// 影響を受け得る関数（または変数の初期化子）一つ。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ImpactRow {
    pub build_profile_id: String,
    pub relation: ImpactRelation,
    /// 関数・初期化子のあるファイル（ルート相対パス）。
    pub path: String,
    /// 関数のID。ファイルスコープの変数の初期化子ならnull。
    pub entity_id: Option<String>,
    /// 関数の名前。初期化子と、名前が決まらない関数（アームごとに名前が違う）ではnull。
    pub symbol: Option<String>,
    /// `path`のモジュール（`--config`の`[[modules]]`）。なければnull。
    pub module: Option<String>,
    /// つながりの根拠の変数。`caller`ではnull。
    pub variable: Option<String>,
    /// 変数の定義のあるファイル。解析したファイルに定義がなければnull。
    pub variable_path: Option<String>,
    /// この関数・初期化子が変数を使う使い方の一覧。`caller`ではnull。
    pub usages: Option<Vec<VariableUsage>>,
    /// この関数・初期化子が変数を使う所（ADR-109）。パス、行、使い方、マクロ名の順。`caller`では
    /// null。
    pub uses: Option<Vec<ImpactPosition>>,
    /// `--function`で指定した関数が変数を使う使い方の一覧。`--variable`と`caller`ではnull。
    pub changed_usages: Option<Vec<VariableUsage>>,
    /// `--base`で、この行の元になった変わったもの。ほかではnull。
    pub changed: Option<ImpactChanged>,
    /// `--base`で、この関係がある側。ほかではnull。
    pub sides: Option<Vec<ImpactSide>>,
}

/// 二つのスナップショットの一方。`base`は変更前、`head`は変更後。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImpactSide {
    Base,
    Head,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImpactEntity {
    Function,
    Variable,
}

/// 変わり方。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImpactHow {
    /// 変更後のスナップショットにしかない。
    Added,
    /// 変更前のスナップショットにしかない。
    Removed,
    /// 書かれた字句が違う。
    Written,
    /// `build_profile_ids`の構成で、プリプロセスの後の字句が違うか、片方でだけコンパイルされる。
    Compiled,
}

/// 変わった関数か変数一つ（ADR-119）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ImpactChange {
    pub entity: ImpactEntity,
    pub path: String,
    pub line: u32,
    /// 変更後のID。変更後になければnull。
    pub entity_id: Option<String>,
    /// 変更前のID。変更前になければnull。
    pub base_entity_id: Option<String>,
    pub symbol: Option<String>,
    /// `path`のモジュール（`--config`の`[[modules]]`）。なければnull。
    pub module: Option<String>,
    /// 一つ以上。`added`・`removed`・`written`・`compiled`の順。
    pub how: Vec<ImpactHow>,
    /// 影響を求めた構成。
    pub build_profile_ids: Vec<String>,
}

/// 行の元になった変わったもの。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, JsonSchema)]
pub struct ImpactChanged {
    pub entity: ImpactEntity,
    pub path: String,
    /// 変更後のID。なくなったものは変更前のID。
    pub entity_id: String,
    pub symbol: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImpactUnfollowedKind {
    Macro,
    Record,
    Enum,
    Other,
}

/// 影響を求められない変更一つ: 片方に多い、関数の外の宣言か指示の行。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ImpactUnfollowed {
    pub side: ImpactSide,
    pub path: String,
    pub start_line: u32,
    pub end_line: u32,
    /// その範囲に定義のあるもの。どれでもなければ`other`。
    pub kind: ImpactUnfollowedKind,
    /// 定義の名前。`other`と名前のないものはnull。
    pub symbol: Option<String>,
}

/// 呼び出し元をたどった関数一つ（ADR-117）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ImpactCaller {
    pub build_profile_id: String,
    /// 関数のあるファイル（ルート相対パス）。
    pub path: String,
    pub entity_id: String,
    /// 関数の名前。名前が決まらない関数ではnull。
    pub symbol: Option<String>,
    /// `path`のモジュール（`--config`の`[[modules]]`）。なければnull。
    pub module: Option<String>,
    /// 始まりからの最も少ない段数。始まりは0。
    pub step: u64,
    /// この関数を直接呼ぶ関数。パス、関数の順。空でも入口とは限らない（`limits`と
    /// `uncompiled_files`を見る）。
    pub callers: Vec<ImpactFunctionRef>,
    /// この関数の名前か、その名前に着くマクロが、コンパイラの見なかった所に書かれているファイル
    /// （ADR-102・ADR-114）。
    pub uncompiled_files: Vec<String>,
}

/// 関数一つの指し方。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, JsonSchema)]
pub struct ImpactFunctionRef {
    pub path: String,
    pub entity_id: String,
    /// 関数の名前。名前が決まらない関数ではnull。
    pub symbol: Option<String>,
}

/// 変数を使う所一つ（ADR-109）。行は解析した時のソースのもの。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, JsonSchema)]
pub struct ImpactPosition {
    /// 書かれたファイル（ルート相対パス）。関数の本体の中で`#include`したファイルなら、行の`path`と
    /// 違う。
    pub path: String,
    pub line: u32,
    pub usage: VariableUsage,
    /// 変数の名前を展開で作る、その行に書かれたマクロの名前。nullでなければ、その行に変数の名前は
    /// 書かれていない。
    #[serde(rename = "macro")]
    pub macro_name: Option<String>,
}

/// コンパイラが見なかった所に書かれた名前一つ（ADR-102）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ImpactUncompiled {
    /// 書かれたファイル（ルート相対パス）。
    pub path: String,
    pub line: u32,
    /// 含む関数のID。関数の外と、展開前の走査が見つけられない関数の中ではnull。
    pub entity_id: Option<String>,
    /// 含む関数の名前。関数の外と、名前が決まらない関数ではnull。
    pub symbol: Option<String>,
    /// その行に書かれたマクロの名前で、置換リストをたどると指定した名前に着くもの（ADR-114）。
    /// 名前そのものが書かれていればnull。
    #[serde(rename = "macro")]
    pub macro_name: Option<String>,
    /// `path`のモジュール（`--config`の`[[modules]]`）。なければnull。
    pub module: Option<String>,
    /// `--base`で、この記録のあるスナップショット。ほかではnull。
    pub side: Option<ImpactSide>,
}

/// 行のつながり。`caller`は指定した関数を直接呼ぶ関数、`variable`は変数を通したつながり。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImpactRelation {
    Caller,
    Variable,
}

/// 一つの構成の行に現れる、異なる関数・ファイル・モジュールの数と、解析が完全でない翻訳単位の数。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ImpactCounts {
    pub build_profile_id: String,
    pub functions: u64,
    pub files: u64,
    pub modules: u64,
    /// この構成の`limits`にある`incomplete_translation_unit`の数。0でなければ、ほかの数は
    /// 見つかった分で、全部とは限らない（ADR-106）。
    pub incomplete_translation_units: u64,
}

/// 見落としがあり得る理由と、それに当たるもの一つ。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, JsonSchema)]
pub struct ImpactLimit {
    pub build_profile_id: String,
    pub reason: ImpactLimitReason,
    /// 当たるもののあるファイル。`ambiguous_name`ではnull。
    pub path: Option<String>,
    /// `address_taken`の関数のID（初期化子ではnull）と、`called_through_pointer`のポインタで
    /// 呼ばれ得る関数のID。ほかの理由ではnull。
    pub entity_id: Option<String>,
    /// `address_taken`の関数の名前、`ambiguous_name`の名前、`called_through_pointer`の関数の
    /// 名前。ほかの理由ではnull。
    pub symbol: Option<String>,
    /// `address_taken`・`copied_variable`の変数。ほかの理由ではnull。
    pub variable: Option<String>,
    /// `--base`で、この理由のあるスナップショット。ほかではnull。
    pub side: Option<ImpactSide>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImpactLimitReason {
    /// 翻訳単位`path`の解析が完全でない。使えないデータベースのエントリ（ADR-091）では、
    /// `path`はデータベースの`file`の文字列。
    IncompleteTranslationUnit,
    /// `symbol`への参照・呼び出しに、定義が2つ以上あって参照先が決まらないものがある。
    AmbiguousName,
    /// 関数・初期化子が`variable`のアドレスを取る。その先の読み書きは追わない。
    AddressTaken,
    /// `path`の`variable`は、読む翻訳単位ごとに別の実体になる（読む翻訳単位でリンケージが違い、
    /// そうなり得るものを含む）。
    CopiedVariable,
    /// `path`のコードが関数`symbol`を値として使う。関数ポインタで呼ばれ得る。
    CalledThroughPointer,
    /// 片方のスナップショットにしかない構成。比べない。
    ProfileInOneSnapshot,
}
