/** A curl command posting one deployment with this token, ready to try from a terminal. */
export function curlSnippet(origin: string, token: string, now: Date): string {
  const deployedAt = `${now.toISOString().slice(0, 19)}Z`;
  return [
    `curl --fail -X POST "${origin}/api/ingest/modules/dora/deployments" \\`,
    `  -H "Authorization: Bearer ${token}" -H "Content-Type: application/json" \\`,
    `  -d '{"externalId":"try-1","service":"web","deployedAt":"${deployedAt}",`,
    `       "outcome":"success","rework":false,"changes":[]}'`,
  ].join('\n');
}

/** A GitHub Actions step for the deploy job; the url and token come from repository secrets. */
export const GITHUB_ACTIONS_STEP = [
  '- name: Report deployment to Bosco',
  '  run: |',
  '    curl --fail -X POST "$BOSCO_URL/api/ingest/modules/dora/deployments" \\',
  '      -H "Authorization: Bearer $DORA_TOKEN" -H "Content-Type: application/json" \\',
  '      -d "{\\"externalId\\":\\"${{ github.run_id }}-${{ github.run_attempt }}\\",' +
    '\\"service\\":\\"web\\",',
  '           \\"deployedAt\\":\\"$(date -u +%Y-%m-%dT%H:%M:%SZ)\\",',
  '           \\"outcome\\":\\"success\\",\\"rework\\":false,',
  '           \\"url\\":\\"${{ github.server_url }}' +
    '/${{ github.repository }}/actions/runs/${{ github.run_id }}\\",',
  '           \\"changes\\":[{\\"sha\\":\\"${{ github.sha }}\\",',
  '           \\"committedAt\\":\\"$(git log -1 --format=%cI)\\"}]}"',
  '  env:',
  '    BOSCO_URL: ${{ secrets.BOSCO_URL }}',
  '    DORA_TOKEN: ${{ secrets.DORA_TOKEN }}',
].join('\n');
