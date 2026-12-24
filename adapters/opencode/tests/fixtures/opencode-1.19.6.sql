-- What OpenCode 1.19.6 wrote to opencode.db for two sessions, each with a subagent,
-- against a made-up provider: the session and part tables as it creates them, and
-- the rows of the tool calls. Folders are renamed to /w/atlas; the rest is as written.
CREATE TABLE `session` (
  `id` text PRIMARY KEY,
  `project_id` text NOT NULL,
  `workspace_id` text,
  `parent_id` text,
  `slug` text NOT NULL,
  `directory` text NOT NULL,
  `path` text,
  `title` text NOT NULL,
  `version` text NOT NULL,
  `share_url` text,
  `summary_additions` integer,
  `summary_deletions` integer,
  `summary_files` integer,
  `summary_diffs` text,
  `metadata` text,
  `cost` real DEFAULT 0 NOT NULL,
  `tokens_input` integer DEFAULT 0 NOT NULL,
  `tokens_output` integer DEFAULT 0 NOT NULL,
  `tokens_reasoning` integer DEFAULT 0 NOT NULL,
  `tokens_cache_read` integer DEFAULT 0 NOT NULL,
  `tokens_cache_write` integer DEFAULT 0 NOT NULL,
  `revert` text,
  `permission` text,
  `agent` text,
  `model` text,
  `time_created` integer NOT NULL,
  `time_updated` integer NOT NULL,
  `time_compacting` integer,
  `time_archived` integer,
  CONSTRAINT `fk_session_project_id_project_id_fk` FOREIGN KEY (`project_id`) REFERENCES `project`(`id`) ON DELETE CASCADE
  );
CREATE TABLE `part` (
  `id` text PRIMARY KEY,
  `message_id` text NOT NULL,
  `session_id` text NOT NULL,
  `time_created` integer NOT NULL,
  `time_updated` integer NOT NULL,
  `data` text NOT NULL,
  CONSTRAINT `fk_part_message_id_message_id_fk` FOREIGN KEY (`message_id`) REFERENCES `message`(`id`) ON DELETE CASCADE
  );
INSERT INTO session VALUES ('ses_d5c195e0effelbSSSglg3nxqKb', 'global', NULL, NULL, 'clever-canyon', '/w/atlas', '', 'Exp one', '1.19.6', NULL, 0, 0, 0, NULL, NULL, 0.0007680000000000002, 610, 55, 12, 240, 0, NULL, NULL, 'build', '{"id":"m1","providerID":"mock","variant":"default"}', 1798046130674, 1798046154708, NULL, NULL);
INSERT INTO session VALUES ('ses_d5c190577ffetnZvvbrAS0p4HK', 'global', NULL, 'ses_d5c195e0effelbSSSglg3nxqKb', 'quick-island', '/w/atlas', '', 'sub (@general subagent)', '1.19.6', NULL, 0, 0, 0, NULL, NULL, 7.8e-05, 60, 5, 2, 40, 0, NULL, '[{"permission":"task","pattern":"*","action":"deny"}]', 'general', '{"id":"m1","providerID":"mock","variant":"default"}', 1798046153352, 1798046153810, NULL, NULL);
INSERT INTO part VALUES ('prt_2a3e6e772001Zsy7oHIAQxX8av', 'msg_2a3e6e67b001CzMha98VwBfMQ6', 'ses_d5c195e0effelbSSSglg3nxqKb', 1798046148466, 1798046148611, '{"type":"tool","tool":"read","callID":"call_1798046148399","state":{"status":"completed","input":{"filePath":"/w/atlas/a.txt"},"output":"<path>/w/atlas/a.txt</path>\n<type>file</type>\n<content>\n1: hello\n\n(End of file - total 1 lines)\n</content>","metadata":{"preview":"hello","truncated":false,"loaded":[],"display":{"type":"file","path":"/w/atlas/a.txt","text":"hello","lineStart":1,"lineEnd":1,"totalLines":1,"truncated":false}},"title":"a.txt","time":{"start":1798046148532,"end":1798046148603}}}');
INSERT INTO part VALUES ('prt_2a3e6ec6f001bpWcPMcEWNJDoG', 'msg_2a3e6eb94001Zb08haSaLiTI00', 'ses_d5c195e0effelbSSSglg3nxqKb', 1798046149743, 1798046149935, '{"type":"tool","tool":"edit","callID":"call_1798046149739","state":{"status":"completed","input":{"filePath":"/w/atlas/a.txt","oldString":"hello","newString":"hello2"},"output":"Edit applied successfully.","metadata":{"diagnostics":{},"diff":"Index: /w/atlas/a.txt\n===================================================================\n--- /w/atlas/a.txt\n+++ /w/atlas/a.txt\n@@ -1,1 +1,1 @@\n-hello\n+hello2\n","filediff":{"file":"/w/atlas/a.txt","patch":"Index: /w/atlas/a.txt\n===================================================================\n--- /w/atlas/a.txt\n+++ /w/atlas/a.txt\n@@ -1,1 +1,1 @@\n-hello\n+hello2\n","additions":1,"deletions":1},"truncated":false},"title":"a.txt","time":{"start":1798046149790,"end":1798046149921}}}');
INSERT INTO part VALUES ('prt_2a3e6f206001xduRtIkyFVLPKx', 'msg_2a3e6f11a001TvaLsIeAmanap4', 'ses_d5c195e0effelbSSSglg3nxqKb', 1798046151174, 1798046151222, '{"type":"tool","tool":"write","callID":"call_1798046151148","state":{"status":"completed","input":{"filePath":"/w/atlas/b.txt","content":"x"},"output":"Wrote file successfully.","metadata":{"diagnostics":{},"filepath":"/w/atlas/b.txt","exists":false,"truncated":false},"title":"b.txt","time":{"start":1798046151188,"end":1798046151205}}}');
INSERT INTO part VALUES ('prt_2a3e6f5d6001XeMVxILsuQ8s93', 'msg_2a3e6f4be001G5NZGAgliKn0gp', 'ses_d5c195e0effelbSSSglg3nxqKb', 1798046152150, 1798046152204, '{"type":"tool","tool":"invalid","callID":"call_1798046152134","state":{"status":"completed","input":{"tool":"apply_patch","error":"Model tried to call unavailable tool ''apply_patch''. Available tools: bash, edit, glob, grep, invalid, question, read, skill, task, todowrite, webfetch, write."},"output":"The arguments provided to the tool are invalid: Model tried to call unavailable tool ''apply_patch''. Available tools: bash, edit, glob, grep, invalid, question, read, skill, task, todowrite, webfetch, write.","metadata":{"truncated":false},"title":"Invalid Tool","time":{"start":1798046152171,"end":1798046152203}}}');
INSERT INTO part VALUES ('prt_2a3e6fa760010yZ35fFjAPFTTT', 'msg_2a3e6f99a001rVdNvk5I7zJUQz', 'ses_d5c195e0effelbSSSglg3nxqKb', 1798046153335, 1798046153784, '{"type":"tool","tool":"task","callID":"call_1798046153282","state":{"status":"completed","input":{"description":"sub","prompt":"do it","subagent_type":"general"},"output":"<task id=\"ses_d5c190577ffetnZvvbrAS0p4HK\" state=\"completed\">\n<task_result>\nok done\n</task_result>\n</task>","metadata":{"parentSessionId":"ses_d5c195e0effelbSSSglg3nxqKb","sessionId":"ses_d5c190577ffetnZvvbrAS0p4HK","model":{"modelID":"m1","providerID":"mock"},"truncated":false},"title":"sub","time":{"start":1798046153370,"end":1798046153782}}}');
INSERT INTO session VALUES ('ses_d5c11cf47ffePucLk76AHVUXjU', 'global', NULL, NULL, 'eager-harbor', '/w/atlas', '', 'Overwrite notes', '1.19.6', NULL, 0, 0, 0, NULL, NULL, 0.000552, 440, 40, 8, 160, 0, NULL, NULL, 'build', '{"id":"gpt-5","providerID":"mock","variant":"default"}', 1798046625976, 1798046633307, NULL, NULL);
INSERT INTO session VALUES ('ses_d5c11b3eeffep9cahy7259jO9y', 'global', NULL, 'ses_d5c11cf47ffePucLk76AHVUXjU', 'shiny-cabin', '/w/atlas', '', 'sub (@general subagent)', '1.19.6', NULL, 0, 0, 0, NULL, NULL, 7.8e-05, 60, 5, 2, 40, 0, NULL, '[{"permission":"task","pattern":"*","action":"deny"}]', 'general', '{"id":"gpt-5","providerID":"mock","variant":"default"}', 1798046632977, 1798046633122, NULL, NULL);
INSERT INTO part VALUES ('prt_2a3ee4489001cUxfEN0V7O9Mh1', 'msg_2a3ee3cbf001uhcFfSbhJYr57b', 'ses_d5c11cf47ffePucLk76AHVUXjU', 1798046631056, 1798046631113, '{"type":"tool","tool":"apply_patch","callID":"call_1798046630988","state":{"status":"completed","input":{"patchText":"*** Begin Patch\n*** Update File: src/lib.ts\n@@\n-one\n+SECRET\n*** Add File: src/new.ts\n+SECRET\n*** Delete File: old.txt\n*** End Patch"},"output":"Success. Updated the following files:\nM src/lib.ts\nA src/new.ts\nD old.txt","metadata":{"diff":"Index: /w/atlas/src/lib.ts\n===================================================================\n--- /w/atlas/src/lib.ts\n+++ /w/atlas/src/lib.ts\n@@ -1,1 +1,1 @@\n-one\n+SECRET\n\nIndex: /w/atlas/src/new.ts\n===================================================================\n--- /w/atlas/src/new.ts\n+++ /w/atlas/src/new.ts\n@@ -0,0 +1,1 @@\n+SECRET\n\nIndex: /w/atlas/old.txt\n===================================================================\n--- /w/atlas/old.txt\n+++ /w/atlas/old.txt\n@@ -1,1 +0,0 @@\n-two\n\n","files":[{"filePath":"/w/atlas/src/lib.ts","relativePath":"src/lib.ts","type":"update","patch":"Index: /w/atlas/src/lib.ts\n===================================================================\n--- /w/atlas/src/lib.ts\n+++ /w/atlas/src/lib.ts\n@@ -1,1 +1,1 @@\n-one\n+SECRET\n","additions":1,"deletions":1},{"filePath":"/w/atlas/src/new.ts","relativePath":"src/new.ts","type":"add","patch":"Index: /w/atlas/src/new.ts\n===================================================================\n--- /w/atlas/src/new.ts\n+++ /w/atlas/src/new.ts\n@@ -0,0 +1,1 @@\n+SECRET\n","additions":1,"deletions":0},{"filePath":"/w/atlas/old.txt","relativePath":"old.txt","type":"delete","patch":"Index: /w/atlas/old.txt\n===================================================================\n--- /w/atlas/old.txt\n+++ /w/atlas/old.txt\n@@ -1,1 +0,0 @@\n-two\n","additions":0,"deletions":2}],"diagnostics":{},"truncated":false},"title":"Success. Updated the following files:\nM src/lib.ts\nA src/new.ts\nD old.txt","time":{"start":1798046631078,"end":1798046631111}}}');
INSERT INTO part VALUES ('prt_2a3ee4828001bC16lcAFNWK7we', 'msg_2a3ee47c0001JUcFNO0efunYoR', 'ses_d5c11cf47ffePucLk76AHVUXjU', 1798046631976, 1798046632016, '{"type":"tool","tool":"apply_patch","callID":"call_1798046631968","state":{"status":"error","input":{"patchText":"*** Begin Patch\n*** Update File: missing.ts\n@@\n-one\n+SECRET\n*** End Patch"},"error":"apply_patch verification failed: Failed to read file to update: /w/atlas/missing.ts","time":{"start":1798046631992,"end":1798046632009}}}');
INSERT INTO part VALUES ('prt_2a3ee49f2001F6bypDTnEiEra5', 'msg_2a3ee49cb0016oGtfZn3iOqY6G', 'ses_d5c11cf47ffePucLk76AHVUXjU', 1798046632435, 1798046632451, '{"type":"tool","tool":"invalid","callID":"call_1798046632432","state":{"status":"completed","input":{"tool":"edit","error":"Model tried to call unavailable tool ''edit''. Available tools: apply_patch, bash, glob, grep, invalid, question, read, skill, task, todowrite, webfetch."},"output":"The arguments provided to the tool are invalid: Model tried to call unavailable tool ''edit''. Available tools: apply_patch, bash, glob, grep, invalid, question, read, skill, task, todowrite, webfetch.","metadata":{"truncated":false},"title":"Invalid Tool","time":{"start":1798046632444,"end":1798046632450}}}');
INSERT INTO part VALUES ('prt_2a3ee4c050016oFvua5Ob38uQd', 'msg_2a3ee4bde001daVdbMhmifdrdb', 'ses_d5c11cf47ffePucLk76AHVUXjU', 1798046632969, 1798046633116, '{"type":"tool","tool":"task","callID":"call_1798046632963","state":{"status":"completed","input":{"description":"sub","prompt":"do it","subagent_type":"general"},"output":"<task id=\"ses_d5c11b3eeffep9cahy7259jO9y\" state=\"completed\">\n<task_result>\nok done\n</task_result>\n</task>","metadata":{"parentSessionId":"ses_d5c11cf47ffePucLk76AHVUXjU","sessionId":"ses_d5c11b3eeffep9cahy7259jO9y","model":{"modelID":"gpt-5","providerID":"mock"},"truncated":false},"title":"sub","time":{"start":1798046632984,"end":1798046633115}}}');
