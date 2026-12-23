// @ts-check
import starlight from '@astrojs/starlight'
import { defineConfig } from 'astro/config'

const repository = 'https://github.com/satvikmaker/rufdb'
const site = 'https://satvikmaker.github.io'
const base = '/rufdb'

export default defineConfig({
  site,
  base,
  integrations: [
    starlight({
      title: 'rufdb',
      description:
        'A small JSON database in a file you can read. Atomic writes and transactions, from JavaScript, Python, Rust, C and the shell.',
      logo: { light: './public/logo-light.svg', dark: './public/logo-dark.svg', alt: '' },
      favicon: '/favicon.svg',
      social: [{ icon: 'github', label: 'GitHub', href: repository }],
      editLink: { baseUrl: `${repository}/edit/main/website/` },
      customCss: [
        '@fontsource-variable/schibsted-grotesk',
        '@fontsource-variable/jetbrains-mono',
        './src/styles/theme.css'
      ],
      head: [
        { tag: 'meta', attrs: { property: 'og:image', content: `${site}${base}/og.png` } },
        { tag: 'meta', attrs: { name: 'twitter:card', content: 'summary_large_image' } }
      ],
      components: { Hero: './src/components/Hero.astro', PageTitle: './src/components/PageTitle.astro' },
      sidebar: [
        {
          label: 'Start here',
          items: [
            'docs',
            'docs/quick-start',
            'docs/features',
            'docs/from-lowdb',
            'docs/when-to-use-it'
          ]
        },
        {
          label: 'Guides',
          items: [
            'docs/guides/recipes',
            'docs/guides/transactions',
            'docs/guides/safe-writes',
            'docs/guides/several-languages',
            'docs/guides/other-formats',
            'docs/guides/testing'
          ]
        },
        {
          label: 'Reference',
          items: [
            { label: 'Overview', slug: 'docs/reference' },
            'docs/reference/javascript',
            'docs/reference/python',
            'docs/reference/rust',
            'docs/reference/c',
            'docs/reference/cli'
          ]
        },
        {
          label: 'Project',
          items: [
            'docs/project/how-it-works',
            'docs/project/comparison',
            { label: 'Releases', link: `${repository}/releases` }
          ]
        }
      ]
    })
  ]
})
