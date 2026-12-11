MATCH (t:Check)-[:DETECTS]->(o:Omission)-[:REVERTS]->(f:File)
WHERE t.id IN $active
RETURN t.id AS id, f.path AS file
ORDER BY id, file
