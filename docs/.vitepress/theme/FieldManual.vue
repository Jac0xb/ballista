<script setup lang="ts">
import AuditFund from './AuditFund.vue';
import { withBase } from 'vitepress';
import TemplateGallery from './TemplateGallery.vue';

// Each step is the SDK call that does it.
const steps = [
  { call: 'defineTemplate()', text: 'Declare accounts, inputs, checks, branches, and program calls.' },
  { call: 'planTemplateUpload() / RunInline', text: 'Store a verified template once (closable or immutable), or run small bytecode inline with zero rent.' },
  { call: 'RunChecked / PolicyVault', text: 'Pin payload hashes and capability flags, attach post-conditions, or delegate scoped authority through grants.' },
];
</script>

<template>
  <div class="manual">
    <section class="cover" aria-labelledby="cover-title">
      <h1 id="cover-title">Execution, <em>composed.</em></h1>
      <div class="cover-copy">
        <p class="cover-description">
          Compile bounded Solana workflows into verifiable <code>BVM2</code> bytecode,
          delegate scoped authority with <code>PolicyVault</code>s and grants, and check outcomes with Lighthouse post-condition trailers.
        </p>
        <div class="cover-links">
          <a class="start-link" :href="withBase('/guide/getting-started')">Get started <span aria-hidden="true">↗</span></a>
          <a class="plain-link" :href="withBase('/guide/policy-vaults')">Policy vaults</a>
          <a class="plain-link" :href="withBase('/guide/studio')">Ballista Studio</a>
          <a class="plain-link" :href="withBase('/guide/mental-model')">How it works</a>
        </div>
        <p class="cover-status">
          <strong>Pre-release &amp; unaudited.</strong> Ballista is a devnet and localnet build, not yet on mainnet.
          No third party has audited the program or SDKs. <AuditFund />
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
