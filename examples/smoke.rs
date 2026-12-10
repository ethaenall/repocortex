use relate::{Database, Value, Error};
use std::collections::BTreeMap;
fn run(path: &str) -> relate::Result<()> {
    let db = Database::open(path)?;
    let mut c = db.connect()?;
    for s in [
        "CREATE CONSTRAINT lesson_id IF NOT EXISTS FOR (l:Lesson) REQUIRE l.id IS UNIQUE",
        "CREATE INDEX lesson_slot IF NOT EXISTS FOR (l:Lesson) ON (l.slot)",
        "CREATE VECTOR INDEX lesson_vec IF NOT EXISTS FOR (l:Lesson) ON (l.embedding) WITH [l.closedAt] OPTIONS {indexConfig: {`vector.dimensions`: 256, `vector.similarity_function`: 'cosine'}}",
    ] { c.query(s).map_err(|e| { eprintln!("schema fail {s}: {e:?}"); e })?; }
    let mk = |i: usize| -> Value { Value::List(std::sync::Arc::new((0..256).map(|j| Value::Float(if j==i {1.0} else {0.0})).collect())) };
    for (id, i, closed) in [("a",0,false),("b",1,true),("c",0,false)] {
        let mut p = BTreeMap::new();
        p.insert("id".into(), Value::String(id.into()));
        p.insert("v".into(), mk(i));
        let q = if closed { "CREATE (:Lesson {id:$id, embedding: vector($v, 256, FLOAT32), closedAt: datetime()})" } else { "CREATE (:Lesson {id:$id, embedding: vector($v, 256, FLOAT32)})" };
        c.query_with_params(q, p)?;
    }
    let mut p = BTreeMap::new(); p.insert("q".into(), mk(1));
    let r = c.query_with_params("MATCH (l:Lesson) SEARCH l IN (VECTOR INDEX lesson_vec FOR vector($q,256,FLOAT32) WHERE l.closedAt IS NULL LIMIT 5) SCORE AS score RETURN l.id AS id, score, valueType(l.embedding) AS t", p)?;
    println!("{path}: cols {:?}", r.header.columns);
    for row in &r.rows { println!("  {:?}", row); }
    c.begin()?; c.query("CREATE (:Tmp {x:1})")?; c.rollback()?;
    c.begin()?; c.query("CREATE (:Tmp {x:2})")?; let bm = c.commit()?;
    let r = c.query("MATCH (t:Tmp) RETURN collect(t.x) AS xs")?; println!("  tx: {:?} bookmark {:?}", r.rows, bm);
    // uniqueness
    match c.query("CREATE (:Lesson {id:'a'})") { Err(e) => println!("  uniq err ok: {e}"), Ok(_) => println!("  UNIQ NOT ENFORCED") }
    let _ = Error::Conflict;
    Ok(())
}
fn main() {
    run(":memory:").unwrap();
    let _ = std::fs::remove_file("/tmp/smoke.rl");
    run("/tmp/smoke.rl").unwrap();
    println!("rl size {}", std::fs::metadata("/tmp/smoke.rl").map(|m| m.len()).unwrap_or(0));
    let db = Database::open("/tmp/smoke.rl").unwrap(); let mut c = db.connect().unwrap();
    println!("reopen: {:?}", c.query("MATCH (n) RETURN count(n)").unwrap().rows);
}
