<script setup lang="ts">
import AuditFund from './AuditFund.vue';
import { withBase } from 'vitepress';
import TemplateGallery from './TemplateGallery.vue';

// Each step is the SDK call that does it.
const steps = [
  { call: 'defineTemplate()', text: 'Describe accounts, inputs, checks, branches, and calls.' },
  { call: 'planTemplateUpload() / RunInline', text: 'Store once (closable or immutable) with a verified CapabilityManifest—or run inline at zero rent.' },
  { call: 'RunChecked / PolicyVault & Grant', text: 'Enforce hashes, capabilities, Lighthouse post-conditions, or scoped vault grants atomically.' },
];
</script>

<template>
  <div class="manual">
    <section class="cover" aria-labelledby="cover-title">
      <h1 id="cover-title">Execution, <em>composed.</em></h1>
      <div class="cover-copy">
        <p class="cover-description">
          Zero-deploy, zero-audit trust compression for Solana. Compile bounded <code>BVM2</code> workflows,
          delegate safely with <code>PolicyVault</code>s &amp; Grants, and bound outcomes with Lighthouse v2 post-conditions.
        </p>
        <div class="cover-links">
          <a class="start-link" :href="withBase('/guide/getting-started')">Get started <span aria-hidden="true">↗</span></a>
          <a class="plain-link" :href="withBase('/guide/policy-vaults')">Policy vaults</a>
          <a class="plain-link" :href="withBase('/guide/studio')">Ballista Studio</a>
          <a class="plain-link" :href="withBase('/guide/mental-model')">How it works</a>
        </div>
        <p class="cover-status">
          <strong>Pre-release &amp; unaudited.</strong> <code>BVM2</code> is a pre-release devnet and localnet build,
          not yet deployed to mainnet. No third party has audited the program or SDKs. <AuditFund />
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
