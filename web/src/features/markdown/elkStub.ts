// Mermaid's ELK layout ships under the EPL or GPL; the build leaves it out and dagre lays out.
export default class ElkUnavailable {
  layout(): Promise<never> {
    return Promise.reject(new Error('The ELK layout is not available, use the default layout'));
  }
}
