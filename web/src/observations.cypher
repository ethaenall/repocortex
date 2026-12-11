MATCH (f:File)<-[:APPLIES_TO]-(l:Lesson)-[:OBSERVED_AT]->(c:Commit)
WHERE l.closedAt IS NULL AND l.source IN ['challenge','witness']
  AND ($all OR f.path IN $files)
OPTIONAL MATCH (l)-[d:DERIVED_FROM]->(t:File)
RETURN l.id AS id, f.path AS file, l.source AS source, l.kind AS kind,
       l.summary AS summary, c.sha AS sha, t.path AS test, l.checkName AS name,
       d.firstLine AS firstLine, d.secondLine AS secondLine
ORDER BY file, id
