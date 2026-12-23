import { defineEcConfig } from '@astrojs/starlight/expressive-code'

export default defineEcConfig({
  themes: ['vitesse-dark', 'vitesse-light'],
  useStarlightUiThemeColors: true,
  defaultProps: {
    // A command needs no picture of a window around it.
    overridesByLang: {
      'sh,console,txt': { frame: 'none' },
      // Signatures: all of one has to be visible.
      'ts,py,rs': { wrap: true }
    }
  },
  styleOverrides: {
    borderRadius: '10px',
    borderColor: 'var(--line)',
    codeBackground: 'var(--panel)',
    codeFontSize: '0.86rem',
    codeLineHeight: '1.7',
    codePaddingInline: '1.1rem',
    uiFontSize: '0.8rem',
    textMarkers: { backgroundOpacity: '22%', borderOpacity: '45%' },
    frames: {
      frameBoxShadowCssValue: 'none',
      editorTabBarBackground: 'var(--panel)',
      editorTabBarBorderBottomColor: 'var(--line)',
      editorActiveTabBackground: 'var(--panel)',
      editorActiveTabForeground: 'var(--muted)',
      editorActiveTabIndicatorTopColor: 'transparent',
      editorActiveTabIndicatorBottomColor: 'transparent',
      editorActiveTabBorderColor: 'transparent'
    }
  },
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
