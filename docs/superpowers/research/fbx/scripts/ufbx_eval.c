// What ufbx makes of a file's animation: each node's local transform, and each
// blend channel's weight, at a number of times from the first key of every
// stack to its last.
//
//   cc -O2 -o ufbx_eval ufbx_eval.c ufbx.c -lm      (ufbx v0.23.1 beside this file)
//   ./ufbx_eval <times> file.fbx ...
//
// One line a value, in the file's own units, with seconds and degrees:
//   file|stack|node|time|tx ty tz|qx qy qz qw|sx sy sz
//   file|stack|~channel|time|weight
//
// The times fall between keys and between frames, so that a reader which
// resamples is held to what it does there as well. `litegen-core/src/mesh/
// testdata/fbx/layers/ufbx.txt` is its output for the files beside it.
#include "ufbx.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

// The first and the last key of all the curves that a stack's layers play.
static void keyed(const ufbx_anim_stack *stack, double *from, double *to) {
    *from = 1e30;
    *to = -1e30;
    for (size_t l = 0; l < stack->layers.count; l++) {
        const ufbx_anim_layer *layer = stack->layers.data[l];
        for (size_t v = 0; v < layer->anim_values.count; v++) {
            for (int axis = 0; axis < 3; axis++) {
                const ufbx_anim_curve *curve = layer->anim_values.data[v]->curves[axis];
                if (!curve || curve->keyframes.count == 0) continue;
                if (curve->min_time < *from) *from = curve->min_time;
                if (curve->max_time > *to) *to = curve->max_time;
            }
        }
    }
}

int main(int argc, char **argv) {
    int times = argc > 1 ? atoi(argv[1]) : 0;
    if (argc < 3 || times < 1) {
        fprintf(stderr, "usage: ufbx_eval <times> <file.fbx>...\n");
        return 2;
    }
    for (int a = 2; a < argc; a++) {
        ufbx_error error;
        ufbx_scene *scene = ufbx_load_file(argv[a], NULL, &error);
        if (!scene) {
            fprintf(stderr, "%s: %s\n", argv[a], error.description.data);
            return 1;
        }
        const char *slash = strrchr(argv[a], '/');
        const char *file = slash ? slash + 1 : argv[a];
        for (size_t s = 0; s < scene->anim_stacks.count; s++) {
            const ufbx_anim_stack *stack = scene->anim_stacks.data[s];
            double from, to;
            keyed(stack, &from, &to);
            for (int i = 0; i < times; i++) {
                double t = from + (to - from) * (i + 0.37) / times;
                for (size_t n = 0; n < scene->nodes.count; n++) {
                    const ufbx_node *node = scene->nodes.data[n];
                    if (node->is_root) continue;
                    ufbx_transform x = ufbx_evaluate_transform(stack->anim, node, t);
                    printf("%s|%s|%s|%.9f|%.9g %.9g %.9g|%.9g %.9g %.9g %.9g|%.9g %.9g %.9g\n", file, stack->name.data, node->name.data, t,
                           x.translation.x, x.translation.y, x.translation.z, x.rotation.x, x.rotation.y, x.rotation.z, x.rotation.w, x.scale.x,
                           x.scale.y, x.scale.z);
                }
                for (size_t c = 0; c < scene->blend_channels.count; c++) {
                    const ufbx_blend_channel *channel = scene->blend_channels.data[c];
                    ufbx_real weight = ufbx_evaluate_blend_weight(stack->anim, channel, t);
                    printf("%s|%s|~%s|%.9f|%.9g\n", file, stack->name.data, channel->name.data, t, weight);
                }
            }
        }
        ufbx_free_scene(scene);
    }
    return 0;
}
