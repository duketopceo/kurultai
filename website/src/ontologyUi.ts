/**
 * Ontology tab: class tree from API `classes` + `class_counts` (not capped entity sample).
 */
import type { ClassInstance, Loadable, OntologyClass } from './next/gen/worksurface/worksurface.tsx';
import type { OntologyEntity, OntologyResponse } from './types.ts';

/** Instances are loaded on class expand — not an empty ready list. */
export const UNLOADED_CLASS_INSTANCES: Loadable<readonly ClassInstance[]> = {
  status: 'loading',
};

export function buildClassTree(onto: OntologyResponse): readonly OntologyClass[] {
  const counts = onto.class_counts ?? {};
  const classRows: OntologyEntity[] =
    onto.classes && onto.classes.length > 0
      ? onto.classes
      : onto.entities.filter((e) => e.kind === 'class');
  return classRows.map((c) => ({
    id: c.id,
    name: c.name || c.id,
    instanceCount: counts[c.id] ?? 0,
    instances: UNLOADED_CLASS_INSTANCES,
  }));
}

export function mergeClassInstances(
  classes: readonly OntologyClass[],
  classId: string,
  instancesLoadable: Loadable<readonly ClassInstance[]>,
): readonly OntologyClass[] {
  return classes.map((row) =>
    row.id === classId ? { ...row, instances: instancesLoadable } : row,
  );
}

export function entitiesToClassInstances(entities: OntologyEntity[]): readonly ClassInstance[] {
  return entities.map((e) => ({ id: e.id, label: e.name || e.id, atomId: e.atom_id || null }));
}