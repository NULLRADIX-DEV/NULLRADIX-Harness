SELECT p.key AS "project_key!", q.number AS "number!",
       dp.key AS "target_project?", dq.number AS "target_number?"
FROM questions q
JOIN projects p ON p.id = q.project_id
LEFT JOIN question_dependencies d
  ON d.question_id = q.id AND d.depends_on_question_id IS NOT NULL
LEFT JOIN questions dq ON dq.id = d.depends_on_question_id
LEFT JOIN projects dp ON dp.id = dq.project_id
ORDER BY q.rid, d.position
