-- scheduled_generation is the newest generation a refresh run has queued as its successor: a run
-- queues generation n + 1 only while this is below it, under the row lock, so a retried run or
-- two runs of one generation queue a single successor.
ALTER TABLE "feed" ADD COLUMN "scheduled_generation" bigint DEFAULT 0 NOT NULL;
