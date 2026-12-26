import {strict as assert} from "node:assert";
import {test} from "node:test";
import {createStateReconciler} from "../host.js";

test("Eine verspätete Speicherantwort aktualisiert den Vollzustand trotz neuer Wiedergabe", () => {
  const reconcile = createStateReconciler();
  const playback = {position: 7};
  reconcile({revision: 10, dirty: true});
  assert.deepEqual(reconcile({revision: 12, partial: true, playback}), {partial: true, playback});
  assert.deepEqual(reconcile({revision: 11, dirty: false, playback: {position: 6}}), {
    revision: 11, dirty: false, playback,
  });
  assert.equal(reconcile({revision: 10, dirty: true}), undefined);
});

test("Wiedergabe und Konvertierung behalten jeweils ihren jüngsten Wert", () => {
  const reconcile = createStateReconciler();
  reconcile({revision: 20, partial: true, playback: null});
  const conversion = {progress: .4};
  assert.deepEqual(reconcile({revision: 19, partial: true, conversion}), {partial: true, conversion});
  assert.equal(reconcile({revision: 18, partial: true, playback: {position: 1}}), undefined);
  assert.deepEqual(reconcile({revision: 18, playback: {position: 1}, conversion: null}), {
    revision: 18, playback: null, conversion,
  });
  assert.deepEqual(reconcile({revision: 21, playback: {position: 2}, conversion: null}), {
    revision: 21, playback: {position: 2}, conversion: null,
  });
  assert.equal(reconcile({revision: 20, partial: true, playback: null}), undefined);
});
