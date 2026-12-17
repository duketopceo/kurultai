/**
 * Ontology tab: class tree from API `classes` + `class_counts` (not capped entity sample).
 */
import type { ClassInstance, Loadable, OntologyClass } from './next/gen/worksurface/worksurface';
import type { OntologyEntity, OntologyResponse } from './types';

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
    instances: { status: 'ready', data: [] as readonly ClassInstance[] },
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
  return entities.map((e) => ({ id: e.id, label: e.name || e.id }));
}