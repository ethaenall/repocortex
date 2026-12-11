// A PROFILE node carrying the new shortest-route metric must survive decoding.
// Compiled only in the disposable upstream checkout by agent-trace.py.
use relate_model::{
    wire::{plan_keys as k, plan_node_wire, KernelRungWire},
    CypherValue as V, IndexMap,
};

#[test]
fn decode_shortest_route() {
    let mut args = IndexMap::new();
    args.insert(k::ID.into(), V::Int(1));
    args.insert(k::DETAILS.into(), V::Str("route".into()));
    args.insert(k::KERNEL_RUNG.into(), V::Str("shortest-route".into()));
    for key in k::METRIC_BLOCK_KEYS.into_iter().chain([
        k::HOPS,
        k::NEIGHBOR_WALKS,
        k::NODE_READS,
        k::SEEK_TIME_NS,
        k::WALK_TIME_NS,
    ]) {
        args.insert(key.into(), V::Int(0));
    }
    let value = V::Map(IndexMap::from([
        (k::ARGS.into(), V::Map(args)),
        (k::OPERATOR_TYPE.into(), V::Str("Match".into())),
        (k::IDENTIFIERS.into(), V::List(vec![])),
    ]));
    assert!(matches!(
        plan_node_wire(&value).metrics.unwrap().kernel,
        Some(KernelRungWire::ShortestRoute)
    ));
}
