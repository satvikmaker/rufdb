/**
 * Rust examples are complete programs, so that they can be checked. As in
 * rustdoc, lines that start with `# ` are only there for that, and not shown.
 */
export default function hideSetup() {
  const visit = node => {
    if (node.type === 'code' && node.lang === 'rust') {
      node.value = node.value
        .split('\n')
        .filter(line => !/^\s*#( |$)/.test(line))
        .join('\n')
    }
    node.children?.forEach(visit)
  }
  return visit
}
