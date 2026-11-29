/**
 * TEST-ONLY. A view of `arr` that counts every element read (`arr[i]`, also from `for…of` and from
 * array methods), so a test can count the work a loop over drawings does instead of timing it.
 */
export function countingArray<T>(arr: readonly T[], counter: { reads: number }): T[] {
  return new Proxy(arr as T[], {
    get(target, key, receiver) {
      if (typeof key === "string" && key !== "length" && String(Number(key)) === key) counter.reads++;
      return Reflect.get(target, key, receiver) as unknown;
    },
  });
}
