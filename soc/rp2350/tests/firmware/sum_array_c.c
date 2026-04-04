// C source compiled with -O2 to exercise GCC's Thumb-2 code generation
// for array iteration. Paired with sum_array_c_startup.s.

int sum_array(const int *arr, int n);

int sum_array(const int *arr, int n) {
    int sum = 0;
    for (int i = 0; i < n; i++) {
        sum += arr[i];
    }
    return sum;
}
