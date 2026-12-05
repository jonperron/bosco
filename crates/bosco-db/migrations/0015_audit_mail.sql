ALTER TABLE core.audit_log DROP CONSTRAINT audit_log_action_known;
ALTER TABLE core.audit_log ADD CONSTRAINT audit_log_action_known CHECK (action IN ('decrypt', 'export', 'erase', 'reencrypt', 'discard', 'purge', 'mail'));
