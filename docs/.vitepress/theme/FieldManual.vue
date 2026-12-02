<script setup lang="ts">
import AuditFund from './AuditFund.vue';
import { withBase } from 'vitepress';
import TemplateGallery from './TemplateGallery.vue';

// Each step is the SDK call that does it.
const steps = [
  {
    call: 'defineTemplate()',
    text: 'Write accounts, inputs, checks, loops, and program calls in TypeScript or Rust.',
  },
  {
    call: 'Upload once or RunInline',
    text: 'Store a verified template once (closable or immutable) or run small bytecode inline with zero rent.',
  },
  {
    call: 'Run or delegate with Grants',
    text: 'Run directly with 0 protocol fee, attach post-conditions, or issue bounded PolicyVault grants to agents and solvers.',
  },
];
</script>

<template>
  <div class="manual">
    <section class="cover" aria-labelledby="cover-title">
      <h1 id="cover-title">Execution, <em>composed.</em></h1>
      <div class="cover-copy">
        <p class="cover-description">
          Write multi-step Solana workflows and spending rules without deploying a custom program.
          Store a verified template once or run it inline, delegate bounded budgets with
          <code>PolicyVault</code>s and grants, and guard every run with post-execution checks.
        </p>
        <div class="cover-links">
          <a class="start-link" :href="withBase('/guide/getting-started')">Get started <span aria-hidden="true">↗</span></a>
          <a class="plain-link" :href="withBase('/studio/')" target="_self">Launch Studio <span aria-hidden="true">↗</span></a>
          <a class="plain-link" :href="withBase('/guide/policy-vaults')">Policy vaults</a>
          <a class="plain-link" :href="withBase('/guide/mental-model')">How it works</a>
        </div>
        <p class="cover-status">
          <strong>Pre-release &amp; unaudited.</strong> Ballista is upgradeable and not yet on mainnet.
          Build from source to test locally or on devnet; no third party has audited the program or SDKs.
          <AuditFund />
          <a :href="withBase('/guide/security#audit-status')">Details</a>
        </p>
      </div>
    </section>

    <TemplateGallery />

    <section class="operating-principle" aria-labelledby="principle-title">
      <h2 class="section-label" id="principle-title">How it works</h2>
      <ol class="principle-steps">
        <li v-for="step in steps" :key="step.call" class="principle-step">
          <code>{{ step.call }}</code>
          <p>{{ step.text }}</p>
        </li>
      </ol>
    </section>
  </div>
</template>
