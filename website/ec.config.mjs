import { defineEcConfig } from '@astrojs/starlight/expressive-code'

export default defineEcConfig({
  plugins: [
    {
      // Rust examples are complete programs, so that they can be checked. As in
      // rustdoc, lines that start with `# ` are only there for that.
      name: 'hide setup',
      hooks: {
        preprocessCode({ codeBlock }) {
          if (codeBlock.language !== 'rust') return
          const lines = codeBlock.getLines().map(({ text }) => text)
          const hidden = [...lines.keys()].filter(i => /^\s*#( |$)/.test(lines[i]))
          if (hidden.length) codeBlock.deleteLines(hidden)
        }
      }
    }
  ]
})
