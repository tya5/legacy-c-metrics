//! legacy-c-metrics のコア型。現在はメトリクスカタログのみを持つ。

mod catalog;

pub use catalog::{
    AggregationClass, Catalog, CatalogStatus, MetricSpec, Phase, Scope, Unit, catalog,
};
