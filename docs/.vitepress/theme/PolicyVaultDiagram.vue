<template>
  <figure
    class="pv-diagram"
    aria-label="How Owner, Template, PolicyVault, Grant, RunAsGrant, and VaultOwnerInvoke fit together"
  >
    <div class="pv-diagram-head">
      <span>Architecture</span>
      <span>Template (rulebook) · PolicyVault (pocket of funds) · Grant (permission slip)</span>
    </div>
    <svg
      class="pv-svg"
      viewBox="0 0 700 320"
      role="img"
      aria-label="Owner creates a Grant linking a Template rulebook to a PolicyVault pocket of funds. A Delegate or Solver calls RunAsGrant (0 fee) to execute CPIs signed by the PolicyVault. Separately, the Owner can always call VaultOwnerInvoke (0 fee) directly to rescue funds."
    >
      <defs>
        <marker id="pv-arrow" viewBox="0 0 10 10" refX="8" refY="5" markerWidth="6" markerHeight="6" orient="auto-start-reverse">
          <path d="M 1 1.5 L 8.5 5 L 1 8.5 z" fill="var(--ink)" />
        </marker>
        <marker id="pv-arrow-signal" viewBox="0 0 10 10" refX="8" refY="5" markerWidth="6" markerHeight="6" orient="auto-start-reverse">
          <path d="M 1 1.5 L 8.5 5 L 1 8.5 z" fill="var(--signal)" />
        </marker>
      </defs>

      <!-- Subtle drafting frame -->
      <rect x="10" y="10" width="680" height="300" fill="none" stroke="var(--rule)" stroke-width="1" />

      <!-- Row 1: Owner -> CreateGrant -> GrantAccount -> Template -->
      <rect x="28" y="34" width="144" height="58" fill="var(--surface)" stroke="var(--ink)" stroke-width="1.2" />
      <text x="100" y="57" text-anchor="middle" class="pv-title">Owner</text>
      <text x="100" y="74" text-anchor="middle" class="pv-sub">Wallet / Squads v4</text>

      <!-- Arrow: Owner -> Grant -->
      <line x1="172" y1="63" x2="254" y2="63" stroke="var(--ink)" stroke-width="1.3" marker-end="url(#pv-arrow)" />
      <text x="213" y="54" text-anchor="middle" class="pv-edge">CreateGrant</text>
      <text x="213" y="77" text-anchor="middle" class="pv-edge-sub">flat SOL fee</text>

      <!-- Grant box -->
      <rect x="260" y="30" width="184" height="66" fill="var(--signal-wash)" stroke="var(--signal)" stroke-width="1.3" />
      <text x="352" y="52" text-anchor="middle" class="pv-title pv-accent">GrantAccount</text>
      <text x="352" y="68" text-anchor="middle" class="pv-sub">Permission slip: who, caps,</text>
      <text x="352" y="83" text-anchor="middle" class="pv-sub">expiry + 128 B state</text>

      <!-- Arrow: Grant -> Template (dashed pin) -->
      <line x1="444" y1="63" x2="508" y2="63" stroke="var(--muted)" stroke-width="1.2" stroke-dasharray="4 3" marker-end="url(#pv-arrow)" />
      <text x="476" y="54" text-anchor="middle" class="pv-edge">pins</text>

      <!-- Template box -->
      <rect x="514" y="34" width="158" height="58" fill="var(--surface)" stroke="var(--ink)" stroke-width="1.2" />
      <text x="593" y="57" text-anchor="middle" class="pv-title">Template</text>
      <text x="593" y="74" text-anchor="middle" class="pv-sub">Immutable rulebook</text>

      <!-- Row 2: Delegate/Solver -> RunAsGrant -> PolicyVault -> Target Program -->
      <rect x="28" y="144" width="144" height="58" fill="var(--surface)" stroke="var(--ink)" stroke-width="1.2" />
      <text x="100" y="167" text-anchor="middle" class="pv-title">Delegate / Solver</text>
      <text x="100" y="184" text-anchor="middle" class="pv-sub">AI agent or keeper</text>

      <!-- Arrow: Delegate -> RunAsGrant (checks Grant + Template) -->
      <line x1="172" y1="173" x2="254" y2="173" stroke="var(--signal)" stroke-width="1.5" marker-end="url(#pv-arrow-signal)" />
      <text x="213" y="164" text-anchor="middle" class="pv-edge pv-accent">RunAsGrant</text>
      <text x="213" y="187" text-anchor="middle" class="pv-edge-sub">0 protocol fee</text>

      <!-- Vertical check link from Grant down to PolicyVault/RunAsGrant -->
      <line x1="352" y1="96" x2="352" y2="136" stroke="var(--signal)" stroke-width="1.2" stroke-dasharray="3 3" marker-end="url(#pv-arrow-signal)" />
      <text x="362" y="121" class="pv-edge-sub">authorizes</text>

      <!-- PolicyVault box -->
      <rect x="260" y="140" width="184" height="66" fill="var(--paper)" stroke="var(--ink)" stroke-width="1.6" />
      <text x="352" y="162" text-anchor="middle" class="pv-title">PolicyVault PDA</text>
      <text x="352" y="178" text-anchor="middle" class="pv-sub">Isolated pocket of funds</text>
      <text x="352" y="193" text-anchor="middle" class="pv-sub">0 B data · 0 rent</text>

      <!-- Arrow: PolicyVault -> Target Program -->
      <line x1="444" y1="173" x2="508" y2="173" stroke="var(--ink)" stroke-width="1.4" marker-end="url(#pv-arrow)" />
      <text x="476" y="164" text-anchor="middle" class="pv-edge">vault CPI</text>

      <!-- Target Program box -->
      <rect x="514" y="144" width="158" height="58" fill="var(--surface)" stroke="var(--ink)" stroke-width="1.2" />
      <text x="593" y="167" text-anchor="middle" class="pv-title">Target Program</text>
      <text x="593" y="184" text-anchor="middle" class="pv-sub">System, Token, Jupiter</text>

      <!-- Row 3: Unconditional Owner Escape Hatch -->
      <path
        d="M 100 92 L 100 120 L 20 120 L 20 264 L 254 264"
        fill="none"
        stroke="var(--ink)"
        stroke-width="1.3"
        stroke-dasharray="6 3"
        marker-end="url(#pv-arrow)"
      />
      <rect x="260" y="238" width="412" height="52" fill="var(--surface)" stroke="var(--ink)" stroke-width="1.2" />
      <text x="276" y="259" class="pv-title">VaultOwnerInvoke (escape hatch · 0 protocol fee)</text>
      <text x="276" y="276" class="pv-sub">Owner signs directly to rescue SOL, tokens, or DeFi positions; bypasses templates &amp; grants</text>

      <!-- Arrow from VaultOwnerInvoke up to PolicyVault -->
      <line x1="352" y1="238" x2="352" y2="212" stroke="var(--ink)" stroke-width="1.3" marker-end="url(#pv-arrow)" />
    </svg>
    <figcaption>
      Funds live in the isolated <code>PolicyVault</code> PDA. Delegates can only act through an active
      <code>GrantAccount</code> and its pinned <code>Template</code>; the owner can revoke grants or call
      <code>VaultOwnerInvoke</code> anytime.
    </figcaption>
  </figure>
</template>

<style scoped>
.pv-diagram {
  margin: 24px 0;
  border: 1px solid var(--ink);
  background: var(--paper);
}
.pv-diagram-head {
  display: flex;
  justify-content: space-between;
  flex-wrap: wrap;
  gap: 8px;
  padding: 10px 14px;
  border-bottom: 1px solid var(--ink);
  font-family: var(--vp-font-family-mono);
  font-size: 10px;
  letter-spacing: 0.04em;
  text-transform: uppercase;
}
.pv-diagram-head span:first-child {
  color: var(--signal);
  font-weight: 600;
}
.pv-diagram-head span:last-child {
  color: var(--muted);
}
.pv-svg {
  display: block;
  width: 100%;
  height: auto;
}
.pv-title {
  font-family: var(--vp-font-family-mono);
  font-size: 12px;
  font-weight: 600;
  fill: var(--ink);
}
.pv-sub {
  font-family: var(--vp-font-family-base);
  font-size: 10.5px;
  fill: var(--muted);
}
.pv-edge {
  font-family: var(--vp-font-family-mono);
  font-size: 10px;
  font-weight: 600;
  fill: var(--ink);
}
.pv-edge-sub {
  font-family: var(--vp-font-family-mono);
  font-size: 9px;
  fill: var(--muted);
}
.pv-accent {
  fill: var(--signal);
}
.pv-diagram figcaption {
  padding: 10px 14px;
  border-top: 1px solid var(--rule);
  font-size: 12px;
  line-height: 1.5;
  color: var(--muted);
}
</style>
