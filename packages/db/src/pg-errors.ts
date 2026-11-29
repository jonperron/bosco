/** The constraint a Postgres error names, read from the driver error Drizzle wraps. */
export function violatedConstraint(error: unknown): string | undefined {
  const cause: unknown = error instanceof Error ? error.cause : undefined;
  if (cause instanceof Object && 'constraint' in cause && typeof cause.constraint === 'string') {
    return cause.constraint;
  }
  return undefined;
}
