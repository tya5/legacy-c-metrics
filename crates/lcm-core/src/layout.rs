//! `lcm layout` の出力（ADR-107）。

use schemars::JsonSchema;
use serde::Serialize;

use crate::{AppliedException, ByteOrder, Incompatibility, TypeKind};

/// 二つのスナップショットの型の配置の比較。封筒の`result`。
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Layout {
    pub base_snapshot_id: i64,
    pub head_snapshot_id: i64,
    /// 除外の期限の判定に使った日付（UTC、`YYYY-MM-DD`）。`--config`がないときはnull。
    pub evaluated_on: Option<String>,
    /// 終了30に数えた`types`の行の数。`--config`がないときはnull。
    pub failing: Option<u64>,
    /// スキーマの版の違い。`--allow-incompatible`で実行したときだけ空でなくなる。
    pub incompatibilities: Vec<Incompatibility>,
    /// baseにだけある構成のID。比べていない。ID順。
    pub base_only_build_profile_ids: Vec<String>,
    /// headにだけある構成のID。比べていない。ID順。
    pub head_only_build_profile_ids: Vec<String>,
    /// `same`の（型、構成）の数。`types`に出したかにかかわらず数える（`--type`・`--config`では
    /// 行にも出る。ないときは出さない）。
    pub same: u64,
    /// 型の名前、ファイル、構成IDの順。
    pub types: Vec<LayoutType>,
}

/// 一つの構成の一つの型。
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct LayoutType {
    /// タグ、なければ最初の別名。headのもの、headになければbaseのもの。
    pub name: String,
    /// 両側に共通の構成のどれでもコンパイルされていない型（`--type`で指定したとき）ではnull。
    pub build_profile_id: Option<String>,
    pub status: LayoutStatus,
    /// `undecided`の理由: 配置か中の定義の`unavailable_reason`、定義が分からなければ
    /// `unknown_target`、対応する型が決まらなければ`ambiguous_name`。ほかではnull。
    pub reason: Option<String>,
    /// この側のこの構成にない型ではnull。
    pub base: Option<LayoutSide>,
    pub head: Option<LayoutSide>,
    /// 道筋、`change`の順。
    pub differences: Vec<LayoutDifference>,
    /// この行に適用した`[[persistent.exceptions]]`。適用していなければnull。
    pub exception: Option<AppliedException>,
}

/// 型の片側の定義の場所と大きさ。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct LayoutSide {
    pub path: String,
    /// `struct`・`union`キーワードの行。
    pub line: u32,
    /// 配置が利用不可ならnull。
    pub size_bytes: Option<i64>,
    pub byte_order: Option<ByteOrder>,
    /// ADR-112: この構成のClangが、定義と同じ宣言で付けた`typedef`の名前（`clang_record_layout`
    /// の`typedef_names`）。配置が利用不可、またはこの側にこの構成の定義がなければnull。
    pub typedef_names: Option<Vec<String>>,
}

/// 型の配置が版の間でどう変わったか。「互換である」とは言わない。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LayoutStatus {
    /// 違いがない。
    Same,
    /// 改名だけ。
    Renamed,
    /// baseの末端と定数が全部そのままか改名で残り、足されたものがあるか、全体が大きくなった。
    Extended,
    /// baseの末端か定数に、なくなったもの、位置・幅・配列・`kind`・値の変わったものがある。
    /// `byte_order`の違いと、全体が小さくなったことも含む。
    Changed,
    /// headのその構成にだけある。
    Added,
    /// baseのその構成にだけある。
    Removed,
    /// 違いは見つからないが、確かめられないところがある（理由は`reason`）。
    Undecided,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LayoutChange {
    Added,
    Removed,
    Moved,
    Resized,
    Retyped,
    Array,
    Renamed,
    Value,
}

/// 配列の一段。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ArrayLevel {
    /// 長さ。長さのない配列はnull。
    pub length: Option<i64>,
    /// 要素の間隔（ビット）。
    pub stride_bits: i64,
}

/// 違いの片側。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct LayoutValue {
    /// 型の先頭からのビット位置（配列は最初の要素）。
    pub offset_bits: i64,
    /// 要素の幅。ビットフィールドは宣言した幅。
    pub size_bits: i64,
    /// 外側の配列から順。配列でなければ空。
    pub array: Vec<ArrayLevel>,
    pub kind: TypeKind,
    /// Clangの正準型の綴り（表示用）。
    pub spelling: String,
    /// `enum`の定数の違いのとき、その名前。ほかではnull。
    pub constant: Option<String>,
    /// `enum`の定数の違いのとき、その値（10進の文字列）。ほかではnull。
    pub value: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct LayoutDifference {
    /// メンバーの名前の道筋（`in.x`、配列は`items[].x`。匿名の入れ子は含めない）。
    pub path: String,
    pub change: LayoutChange,
    /// `added`ではnull。
    pub base: Option<LayoutValue>,
    /// `removed`ではnull。
    pub head: Option<LayoutValue>,
}
